//! One running copy of a program. The first start owns a well-known name
//! on the session bus and serves `org.freedesktop.Application` under it;
//! a later start hands its request to that copy ([`claim`]) and exits.
//! The later start's xdg-activation token and its by-key mark ride along as
//! platform data ([`Handoff`]), so the running copy can raise its window with
//! them. A start without a token (typed in a terminal) gets the compositor's for it.
//! A copy that claimed with [`claim_live`] answers only once its event loop has taken the
//! request ([`Requests::next`]), so a later start whose request a hung copy never takes runs
//! alone. Both sides time that wait from the owner's `Checked` signal, sent once the caller is
//! admitted, so a slow admission check cannot have the owner answer after the caller gave up.
//! Until the owner's program calls [`Requests::wake_with`], for at most [`STARTING`] after the
//! claim, it is still starting, and answers at once: the request waits in the queue for its first
//! window.
//! A program whose copies each show one of many things claims one name per thing instead
//! ([`claim_shown`]): a start of a thing a copy shows hands its request to that copy. One the
//! copy answered while starting is dropped if its window has left that thing by the time it is
//! taken.

use crate::mutex::lock;
use crate::peer::HostOnly;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::message::{Header, Type};
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant};

const INTERFACE: &str = "org.freedesktop.Application";
/// The signal a [`claim_live`] owner sends a caller it admitted, on the object it serves.
const CHECKED: (&str, &str) = ("org.reprise.Instance", "Checked");
const TOKEN: &str = "activation-token";
const BY_KEY: &str = "reprise-keyboard-launch";

/// Set to `1` on a program the desktop started from the keyboard: its first window opens
/// with cues showing.
pub const KEYBOARD_LAUNCH_ENV: &str = "REPRISE_KEYBOARD_LAUNCH";

/// What a start hands the running copy: its xdg-activation token, and whether
/// it came from the keyboard, so the raised window shows its cues.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Handoff {
    pub token: Option<String>,
    pub by_key: bool,
}

impl Handoff {
    /// This process's own start, from `XDG_ACTIVATION_TOKEN` and [`KEYBOARD_LAUNCH_ENV`].
    pub fn from_env() -> Handoff {
        Handoff {
            token: std::env::var("XDG_ACTIVATION_TOKEN")
                .ok()
                .and_then(usable_token),
            by_key: std::env::var_os(KEYBOARD_LAUNCH_ENV).is_some_and(|v| v == "1"),
        }
    }

    /// As `org.freedesktop.Application` platform data: `activation-token`
    /// and `reprise-keyboard-launch`.
    pub fn platform_data(&self) -> HashMap<&'static str, Variant<'static>> {
        let mut data = HashMap::new();
        if let Some(token) = &self.token {
            data.insert(TOKEN, Variant::from(token.clone()));
        }
        if self.by_key {
            data.insert(BY_KEY, Variant::from(true));
        }
        data
    }

    /// Hand this start to child `c`: the token as `XDG_ACTIVATION_TOKEN`, and as
    /// `DESKTOP_STARTUP_ID`, which an X11 program gives back on its window; by key as
    /// [`KEYBOARD_LAUNCH_ENV`]. Unset ones are removed so ours never leak.
    pub fn apply(&self, c: &mut std::process::Command) {
        for var in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
            match &self.token {
                Some(t) => c.env(var, t),
                None => c.env_remove(var),
            };
        }
        match self.by_key {
            true => c.env(KEYBOARD_LAUNCH_ENV, "1"),
            false => c.env_remove(KEYBOARD_LAUNCH_ENV),
        };
    }

    pub fn from_platform_data(data: &HashMap<String, OwnedVariant>) -> Handoff {
        Handoff {
            token: data
                .get(TOKEN)
                .and_then(|v| <&str>::try_from(&**v).ok())
                .map(str::to_string)
                .and_then(usable_token),
            by_key: data
                .get(BY_KEY)
                .and_then(|v| bool::try_from(&**v).ok())
                .unwrap_or(false),
        }
    }
}

/// The longest activation token a start hands on; it must fit one 4096-byte Wayland request.
const TOKEN_MAX: usize = 1024;

pub(crate) fn usable_token(token: String) -> Option<String> {
    Some(token).filter(|t| !t.is_empty() && t.len() <= TOKEN_MAX)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// An action and its string parameters (`ActivateAction`), None for a
    /// plain `Activate`.
    pub action: Option<(String, Vec<String>)>,
    pub handoff: Handoff,
}

/// What [`claim`] found.
pub enum Claim {
    First(Requests),
    /// Another copy runs and took the request: exit.
    Handed,
    /// No session bus, or no answer from the copy that owns the name: run
    /// as if alone.
    Alone,
}

type Wake = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

/// Settled once by whichever side comes first: the event loop taking or refusing a
/// [`claim_live`] request, or the owner giving up on it.
#[derive(Clone, Default)]
struct Settled(Arc<AtomicU8>);

const PENDING: u8 = 0;
const TAKEN: u8 = 1;
const REFUSED: u8 = 2;

impl Settled {
    /// Whether this call settled it, as `how`.
    fn settle(&self, how: u8) -> bool {
        (self.0)
            .compare_exchange(PENDING, how, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    fn is(&self, how: u8) -> bool {
        self.0.load(Ordering::Acquire) == how
    }
}

/// A request as the owner queued it.
struct Queued {
    request: Request,
    settled: Option<Settled>,
    /// For a [`claim_shown`] owner, the object path the call was checked under.
    under: Option<String>,
}

pub struct Requests {
    rx: Receiver<Queued>,
    wake: Wake,
    answers: Option<Answers>,
}

/// What a [`claim_shown`] copy answers for: the object path of the name it asked for last, until
/// [`Requests::gone`].
#[derive(Default)]
struct Answering {
    path: Option<String>,
    gone: bool,
}

type Answers = Arc<Mutex<Answering>>;

impl Requests {
    /// Call `wake` after each request from now on. One that came before
    /// waits in [`Requests::next`] without a call. A [`claim_live`] owner answers at once until
    /// this is called or [`STARTING`] passes, and waits for its loop from then on.
    pub fn wake_with(&self, wake: impl Fn() + Send + 'static) {
        *lock(&self.wake) = Some(Box::new(wake));
    }

    /// A [`claim_shown`] copy whose window is going, though the program still runs: every later
    /// start is refused, and opens a window of its own.
    pub fn gone(&self) {
        if let Some(answers) = &self.answers {
            lock(answers).gone = true;
        }
    }

    /// The next request, taken: a [`claim_live`] owner answers its caller now. One its owner gave
    /// up on is skipped, as its caller runs alone.
    pub fn next(&self) -> Option<Request> {
        self.take(|_| true)
    }

    /// [`Requests::next`] for a [`claim_shown`] copy whose window answers for `shows` now: a
    /// request checked under another name, which the window has left since, is refused, and its
    /// start opens a window of its own. One answered while the copy was starting, whose caller
    /// has exited, is dropped.
    pub fn next_for(&self, shows: Option<&str>) -> Option<Request> {
        let shows = shows.map(path);
        self.take(|q| q.under.is_none() || q.under == shows)
    }

    fn take(&self, keep: impl Fn(&Queued) -> bool) -> Option<Request> {
        loop {
            let q = self.rx.try_recv().ok()?;
            if !keep(&q) {
                match &q.settled {
                    Some(settled) => {
                        settled.settle(REFUSED);
                    }
                    None => log::info!("a start answered while starting named a place left since"),
                }
                continue;
            }
            if q.settled.is_none_or(|s| s.settle(TAKEN)) {
                return Some(q.request);
            }
        }
    }
}

/// Own `name`, or hand `action` (None: just raise the window) and this
/// start's [`Handoff`] to the copy that owns it. An owner in a sandbox gets nothing, and this
/// copy runs alone. The first copy owns the name again on each session bus connection made after
/// its own closes.
pub fn claim(name: &str, action: Option<(String, Vec<String>)>) -> Claim {
    claim_on(name, action, None, crate::session)
}

/// [`claim`] for a program whose window must come up even while its running copy hangs: the
/// owner answers a later start once its event loop takes the request, and a start with no
/// answer within `within` of the owner admitting it runs alone. An owner that never admits it
/// fails the call at [`crate::METHOD_TIMEOUT`].
pub fn claim_live(name: &str, action: Option<(String, Vec<String>)>, within: Duration) -> Claim {
    claim_on(name, action, Some(within), crate::session)
}

fn claim_on(
    name: &str,
    action: Option<(String, Vec<String>)>,
    live: Option<Duration>,
    connect: impl Fn() -> zbus::Result<Connection> + Send + 'static,
) -> Claim {
    claim_in(name, action, live, connect, Path::new("/proc"))
}

/// [`claim_on`] judging the owner by its process under `proc`.
fn claim_in(
    name: &str,
    action: Option<(String, Vec<String>)>,
    live: Option<Duration>,
    connect: impl Fn() -> zbus::Result<Connection> + Send + 'static,
    proc: &Path,
) -> Claim {
    let conn = match connect() {
        Ok(c) => c,
        Err(e) => {
            log::info!("no session bus, so no single instance: {e}");
            return Claim::Alone;
        }
    };
    let (app, requests) = owner(live, None);
    match own(&conn, name, app.clone(), RequestNameFlags::DO_NOT_QUEUE) {
        Ok(true) => {
            keep(name.to_string(), conn, app, connect);
            Claim::First(requests)
        }
        Ok(false) => hand_over(&conn, name, action, live, proc),
        Err(e) => {
            log::warn!("could not own {name}: {e}");
            Claim::Alone
        }
    }
}

/// An owner's object and the requests it takes.
fn owner(live: Option<Duration>, answers: Option<Answers>) -> (Application, Requests) {
    let (tx, rx) = channel();
    let wake = Wake::default();
    let app = Application {
        tx,
        wake: wake.clone(),
        host_only: HostOnly::default(),
        live: live.map(owner_wait),
        starting_until: Instant::now() + STARTING,
        answers: answers.clone(),
    };
    (app, Requests { rx, wake, answers })
}

/// Hands `action` to the copy that owns `name`, unless it runs in a sandbox under `proc`.
fn hand_over(
    conn: &Connection,
    name: &str,
    action: Option<(String, Vec<String>)>,
    live: Option<Duration>,
    proc: &Path,
) -> Claim {
    let Some(owner) = crate::wait(crate::peer::owner(conn, name)) else {
        log::info!("{name} lost its owner; running alone");
        return Claim::Alone;
    };
    if crate::wait(crate::peer::sandboxed_under(conn, &owner, proc)) {
        log::warn!("{name} is owned by a sandboxed program, which gets nothing; running alone");
        return Claim::Alone;
    }
    match hand(conn, &owner, name, action, live) {
        Ok(()) => Claim::Handed,
        Err(e) => {
            log::warn!("the running copy of {name} did not answer: {e}");
            Claim::Alone
        }
    }
}

/// What [`claim_shown`] found.
pub enum Shown {
    First(Requests, Showing),
    /// A copy showing the same thing took the request: exit.
    Handed,
    /// No session bus: run as if alone.
    Alone,
}

/// For a program each of whose copies shows one of many things at a time, one name per thing:
/// a copy answers for the name of what it shows ([`Showing::show`]). With `hand`, a start of a
/// thing a copy shows already hands that copy its request as [`claim_live`] does, and exits;
/// without, or when that copy does not answer, this copy queues for the name and takes it over
/// once the owner lets it go. A copy refuses a start for a name it no longer answers for.
pub fn claim_shown(name: Option<&str>, hand: bool, within: Duration) -> Shown {
    claim_shown_on(name, hand, within, crate::session)
}

/// [`claim_shown`] on the connections `connect` makes: one now, another once that one closes.
fn claim_shown_on(
    name: Option<&str>,
    hand: bool,
    within: Duration,
    connect: impl Fn() -> zbus::Result<Connection> + Send + 'static,
) -> Shown {
    let conn = match connect() {
        Ok(c) => c,
        Err(e) => {
            log::info!("no session bus, so no window takes another's start: {e}");
            return Shown::Alone;
        }
    };
    let answers = Answers::default();
    let (app, requests) = owner(Some(within), Some(answers.clone()));
    let mut showing = Showing {
        conn,
        connect: Box::new(connect),
        app,
        answers,
        name: None,
    };
    if let Some(name) = name.filter(|_| hand) {
        match showing.ask(name, RequestNameFlags::DO_NOT_QUEUE) {
            Ok(true) => showing.name = Some(name.to_string()),
            Ok(false) => {
                let proc = Path::new("/proc");
                let handed = hand_over(&showing.conn, name, None, Some(within), proc);
                if let Claim::Handed = handed {
                    return Shown::Handed;
                }
            }
            Err(e) => log::warn!("could not own {name}: {e}"),
        }
    }
    showing.show(name);
    Shown::First(requests, showing)
}

/// The name a [`claim_shown`] copy answers for, moved as what it shows changes.
pub struct Showing {
    conn: Connection,
    connect: Box<dyn Fn() -> zbus::Result<Connection> + Send>,
    app: Application,
    answers: Answers,
    name: Option<String>,
}

impl Showing {
    /// Answers for `name` from now on, queued behind a copy that owns it already, and no longer
    /// for the name before; None answers for none. Blocks on the bus.
    pub fn show(&mut self, name: Option<&str>) {
        if self.conn.is_closed() {
            match (self.connect)() {
                // The names went with the closed connection.
                Ok(conn) => (self.conn, self.name) = (conn, None),
                Err(e) => log::warn!("no session bus to answer for what the window shows: {e}"),
            }
        }
        if self.name.as_deref() == name {
            return;
        }
        if let Some(old) = self.name.take() {
            lock(&self.answers).path = None;
            if let Err(e) = crate::wait(self.conn.release_name(old.as_str())) {
                log::warn!("could not let go of {old}: {e}");
            }
            let path = path(&old);
            let server = self.conn.object_server();
            let _ = crate::wait(server.remove::<Application, _>(path.as_str()));
        }
        let Some(name) = name else {
            return;
        };
        match self.ask(name, RequestNameFlags::empty()) {
            Ok(_) => self.name = Some(name.to_string()),
            Err(e) => log::warn!("could not ask for {name}: {e}"),
        }
    }

    /// Answers for `name` and asks the bus for it with `flags`: whether this copy owns it.
    fn ask(&mut self, name: &str, flags: RequestNameFlags) -> zbus::Result<bool> {
        lock(&self.answers).path = Some(path(name));
        let asked = own(&self.conn, name, self.app.clone(), flags);
        let queued = flags.is_empty() && asked.is_ok();
        if !matches!(asked, Ok(true)) && !queued {
            lock(&self.answers).path = None;
        }
        asked
    }
}

/// Sends `action` (None: Activate) and this start's [`Handoff`] to `name`'s object at the
/// checked unique name `owner`, as the well-known name may change hands meanwhile. Without `live`
/// the call fails at [`crate::METHOD_TIMEOUT`]; with it, when the owner has not sent `Checked`
/// by then, or not answered `live` after it did.
fn hand(
    conn: &Connection,
    owner: &str,
    name: &str,
    action: Option<(String, Vec<String>)>,
    live: Option<Duration>,
) -> zbus::Result<()> {
    let path = path(name);
    let data = Handoff::from_env().platform_data();
    crate::wait(async {
        let app = zbus::proxy::Builder::<zbus::Proxy>::new(conn)
            .destination(owner)
            .path(path.as_str())
            .interface(INTERFACE)
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        let none = zbus::proxy::MethodFlags::empty();
        // call_with_flags skips the connection's method timeout, which the waits below replace.
        let call = async {
            match action {
                Some((action, params)) => {
                    let params: Vec<Variant> = params.into_iter().map(Variant::from).collect();
                    let body = (action, params, data);
                    app.call_with_flags::<_, _, ()>("ActivateAction", none, &body)
                        .await
                }
                None => {
                    app.call_with_flags::<_, _, ()>("Activate", none, &(data,))
                        .await
                }
            }
            .map(drop)
        };
        let Some(within) = live else {
            return crate::within(crate::METHOD_TIMEOUT, call).await;
        };
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(owner)
            .path(path.as_str())
            .interface(CHECKED.0)
            .member(CHECKED.1)
            .build()?;
        // Subscribed before the call, which the owner's `Checked` would otherwise beat.
        let mut checked = MessageStream::for_match_rule(rule, conn, None).await?;
        let late = async {
            let heard = futures_lite::StreamExt::next(&mut checked);
            if crate::within(crate::METHOD_TIMEOUT, async { Ok(heard.await) })
                .await
                .is_err()
            {
                return Err(zbus::Error::Failure(format!(
                    "not checked within {:?}",
                    crate::METHOD_TIMEOUT
                )));
            }
            async_io::Timer::after(within).await;
            Err(zbus::Error::Failure(format!(
                "no answer within {within:?} of the check"
            )))
        };
        futures_lite::future::or(call, late).await
    })
}

/// How long a [`claim_live`] owner waits for its event loop to take a request: short of its
/// caller's `within`, so the caller hears the refusal before it gives up on its own.
fn owner_wait(within: Duration) -> Duration {
    within.saturating_sub(Duration::from_millis(300))
}

/// Serves `app` on `conn`, then asks for `name` with `flags`: whether this copy owns it. Served
/// first, so no caller finds the name without it, and taken off again unless this copy owns the
/// name or waits in its queue.
fn own(
    conn: &Connection,
    name: &str,
    app: Application,
    flags: RequestNameFlags,
) -> zbus::Result<bool> {
    let path = path(name);
    crate::wait(conn.object_server().at(path.as_str(), app))?;
    match crate::wait(conn.request_name_with_flags(name, flags)) {
        Ok(RequestNameReply::PrimaryOwner) => Ok(true),
        Ok(RequestNameReply::InQueue) => Ok(false),
        Ok(_) | Err(zbus::Error::NameTaken) => {
            let _ = crate::wait(conn.object_server().remove::<Application, _>(path.as_str()));
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

/// Each time `conn` closes, owns `name` again serving `app` on the connection `connect` makes
/// next, with [`crate::reconnect_pause`] between tries; stops once another copy owns the name.
fn keep(
    name: String,
    conn: Connection,
    app: Application,
    connect: impl Fn() -> zbus::Result<Connection> + Send + 'static,
) {
    let spawned = std::thread::Builder::new()
        .name("instance".into())
        .spawn(move || {
            let (mut conn, mut pause) = (conn, Duration::ZERO);
            loop {
                let up = Instant::now();
                crate::wait(conn.closed());
                log::warn!("{name}: lost the session bus connection");
                pause = crate::reconnect_pause(pause, up.elapsed());
                conn = loop {
                    std::thread::sleep(pause);
                    let owned = connect().and_then(|c| {
                        let flags = RequestNameFlags::DO_NOT_QUEUE;
                        Ok((own(&c, &name, app.clone(), flags)?, c))
                    });
                    match owned {
                        Ok((true, c)) => break c,
                        Ok((false, _)) => {
                            log::warn!("{name}: another copy owns the name now");
                            return;
                        }
                        Err(e) => log::warn!("{name}: could not own the name again: {e}"),
                    }
                    pause = crate::reconnect_pause(pause, Duration::ZERO);
                };
            }
        });
    if let Err(e) = spawned {
        log::warn!("no thread to own a single-instance name again after a bus restart: {e}");
    }
}

/// The object path `org.freedesktop.Application` names for a bus name:
/// `/org/reprise/Settings` for `org.reprise.Settings`.
fn path(name: &str) -> String {
    format!("/{}", name.replace('.', "/"))
}

/// How long after its claim a [`claim_live`] owner that has not called [`Requests::wake_with`]
/// counts as starting. One stuck past it refuses later starts as a hung loop does, so they run.
const STARTING: Duration = Duration::from_secs(5);

/// How long a hand-off waits for the compositor's token: well under the second start's
/// [`crate::METHOD_TIMEOUT`], so its `Activate` never times out into a second running copy.
const MINT_WAIT: Duration = Duration::from_secs(1);

#[derive(Clone)]
struct Application {
    tx: Sender<Queued>,
    wake: Wake,
    host_only: HostOnly,
    /// For a [`claim_live`] owner, how long a call waits for the event loop to take its request.
    live: Option<Duration>,
    /// Until when an owner with no [`Requests::wake_with`] yet counts as starting.
    starting_until: Instant,
    /// For a [`claim_shown`] owner, what it answers for: a call for anything else is refused.
    answers: Option<Answers>,
}

impl Application {
    /// Refuses a caller in a sandbox. Else hands the request on with the compositor's token for
    /// its caller, given while the caller's process holds the keyboard
    /// ([`crate::tray::activation_for`]), else the one it brought (which may be spent: a shell can
    /// inherit its terminal's). A [`claim_live`] owner tells the caller `Checked` first, and once
    /// running waits for its event loop to take the request, refusing the call when the loop does
    /// not in time.
    async fn send(
        &self,
        conn: &Connection,
        header: &Header<'_>,
        action: Option<(String, Vec<String>)>,
        data: &HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<()> {
        self.host_only.check(conn, header).await?;
        self.answers_for(header)?;
        let start = Instant::now();
        if self.live.is_some()
            && let (Some(caller), Some(path)) = (header.sender(), header.path())
            && let Err(e) = (conn)
                .emit_signal(Some(caller.as_str()), path, CHECKED.0, CHECKED.1, &())
                .await
        {
            log::warn!("could not tell {caller} it was checked: {e}");
        }
        let mut handoff = Handoff::from_platform_data(data);
        if let Some(caller) = header.sender() {
            let minted = crate::tray::activation_for(conn, caller);
            let late = async {
                async_io::Timer::after(MINT_WAIT).await;
                log::info!("no activation for {caller} within {MINT_WAIT:?}");
                None
            };
            if let Some(t) = futures_lite::future::or(minted, late).await {
                handoff.token = Some(t);
            }
        }
        let settled = {
            // Held until the request is queued, so a move cannot let the name go in between.
            let answers = self.answers.as_ref().map(|a| lock(a));
            if let Some(answers) = &answers {
                answers.check(header)?;
            }
            let wake = lock(&self.wake);
            let starting = wake.is_none() && Instant::now() < self.starting_until;
            let settled = self.live.filter(|_| !starting).map(|_| Settled::default());
            let queued = Queued {
                request: Request { action, handoff },
                settled: settled.clone(),
                under: answers.as_ref().and_then(|a| a.path.clone()),
            };
            if (self.tx).send(queued).is_ok()
                && let Some(wake) = &*wake
            {
                wake();
            }
            settled
        };
        let (Some(wait), Some(settled)) = (self.live, settled) else {
            return Ok(());
        };
        let until = start + wait;
        while settled.is(PENDING) && Instant::now() < until {
            async_io::Timer::after(Duration::from_millis(20)).await;
        }
        if settled.settle(REFUSED) {
            log::warn!("the event loop did not take a request within {wait:?}; refused");
            return Err(zbus::fdo::Error::Failed(
                "the running copy is not answering".into(),
            ));
        }
        if settled.is(REFUSED) {
            return Err(shows_else());
        }
        Ok(())
    }
}

impl Application {
    /// Refuses a call to a [`claim_shown`] owner for a name it has let go of, or whose window
    /// went: the call may have been sent before.
    fn answers_for(&self, header: &Header<'_>) -> zbus::fdo::Result<()> {
        match &self.answers {
            Some(answers) => lock(answers).check(header),
            None => Ok(()),
        }
    }
}

impl Answering {
    fn check(&self, header: &Header<'_>) -> zbus::fdo::Result<()> {
        let called = header.path().map(|p| p.as_str());
        if self.gone || self.path.is_none() || self.path.as_deref() != called {
            return Err(shows_else());
        }
        Ok(())
    }
}

fn shows_else() -> zbus::fdo::Error {
    zbus::fdo::Error::Failed("this window shows something else now".into())
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    async fn activate(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
        platform_data: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<()> {
        self.send(conn, &header, None, &platform_data).await
    }

    /// Files are not something a Reprise program opens this way; the
    /// window is raised.
    async fn open(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
        _uris: Vec<String>,
        platform_data: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<()> {
        self.send(conn, &header, None, &platform_data).await
    }

    async fn activate_action(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
        action_name: String,
        parameter: Vec<OwnedVariant>,
        platform_data: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<()> {
        let params = parameter
            .iter()
            .filter_map(|v| <&str>::try_from(&**v).ok().map(str::to_string))
            .collect();
        self.send(conn, &header, Some((action_name, params)), &platform_data)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn received(h: &Handoff) -> Handoff {
        let data = h
            .platform_data()
            .into_iter()
            .map(|(k, v)| (k.to_string(), OwnedVariant::try_from(v).expect("owned")))
            .collect();
        Handoff::from_platform_data(&data)
    }

    #[test]
    fn a_child_gets_the_handed_token_and_by_key_mark_and_never_this_process_s_own() {
        let env = |handoff: &Handoff| {
            let mut c = std::process::Command::new("true");
            handoff.apply(&mut c);
            let mut envs: Vec<_> = c
                .get_envs()
                .map(|(k, v)| (k.to_os_string(), v.map(|v| v.to_os_string())))
                .collect();
            envs.sort();
            envs
        };
        let given = Handoff {
            token: Some("t".into()),
            by_key: true,
        };
        assert_eq!(
            env(&given),
            [
                ("DESKTOP_STARTUP_ID".into(), Some("t".into())),
                ("REPRISE_KEYBOARD_LAUNCH".into(), Some("1".into())),
                ("XDG_ACTIVATION_TOKEN".into(), Some("t".into())),
            ]
        );
        assert_eq!(
            env(&Default::default()),
            [
                ("DESKTOP_STARTUP_ID".into(), None),
                ("REPRISE_KEYBOARD_LAUNCH".into(), None),
                ("XDG_ACTIVATION_TOKEN".into(), None),
            ]
        );
    }

    #[test]
    fn a_handoff_survives_the_platform_data() {
        let h = Handoff {
            token: Some("t-1".into()),
            by_key: true,
        };
        assert_eq!(received(&h), h);
        let pointer = Handoff {
            token: Some("t-2".into()),
            by_key: false,
        };
        assert!(!pointer.platform_data().contains_key(BY_KEY));
        assert_eq!(received(&pointer), pointer);
        assert_eq!(received(&Handoff::default()), Handoff::default());
    }

    #[test]
    fn a_token_too_long_for_one_wayland_request_is_dropped() {
        let with = |t: String| Handoff {
            token: Some(t),
            by_key: true,
        };
        let short = "a".repeat(100);
        assert_eq!(received(&with(short.clone())), with(short.clone()));
        assert_eq!(usable_token(short.clone()), Some(short));
        let long = "a".repeat(5000);
        assert_eq!(received(&with(long.clone())).token, None);
        assert_eq!(usable_token(long), None);
        assert_eq!(usable_token(String::new()), None);
    }

    async fn call(
        conn: &Connection,
        (to, path, member): (&str, &str, &str),
        body: &(impl serde::Serialize + zbus::DynamicType),
    ) -> zbus::Result<()> {
        conn.call_method(Some(to), path, Some(INTERFACE), member, body)
            .await
            .map(drop)
    }

    /// What a call of `member` from another peer on `bus` leaves: its reply and the requests an
    /// [`Application`] reading processes under `proc` received.
    fn activated(
        bus: &crate::peer::tests::Bus,
        proc: &std::path::Path,
        member: &str,
    ) -> (zbus::Result<()>, Vec<Request>) {
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (server, caller) = (connect(), connect());
        let (tx, rx) = channel();
        let app = Application {
            tx,
            wake: Wake::default(),
            host_only: HostOnly::under(proc),
            live: None,
            starting_until: Instant::now() + STARTING,
            answers: None,
        };
        let path = path("org.example.App");
        let server_name = server.unique_name().unwrap().to_string();
        let data = Handoff::default().platform_data();
        let reply = zbus::block_on(async {
            crate::testbus::serve(&server, path.as_str(), app).await;
            let to = (server_name.as_str(), path.as_str(), member);
            match member {
                "ActivateAction" => {
                    let params: Vec<Variant> = vec![Variant::from("x")];
                    call(&caller, to, &("new", params, data)).await
                }
                "Open" => call(&caller, to, &(Vec::<String>::new(), data)).await,
                _ => call(&caller, to, &(data,)).await,
            }
        });
        (reply, rx.try_iter().map(|q: Queued| q.request).collect())
    }

    /// A first copy whose bus went away owns its name on the bus that replaced it, where a later
    /// start hands it its request.
    #[test]
    fn the_first_copy_owns_its_name_again_on_a_restarted_bus() {
        let Some(first) = crate::testbus::bus() else {
            return;
        };
        let address = Arc::new(Mutex::new(first.1.clone()));
        let at = address.clone();
        let connect = move || {
            let address = lock(&at).clone();
            crate::connect(zbus::connection::Builder::address(address.as_str()))
        };
        let name = "org.example.Single";
        let Claim::First(requests) = claim_on(name, None, None, connect.clone()) else {
            panic!("the first start owns the name");
        };
        let Some(second) = crate::testbus::bus() else {
            return;
        };
        *lock(&address) = second.1.clone();
        drop(first);
        let probe = connect().unwrap();
        let dbus = crate::wait(zbus::fdo::DBusProxy::new(&probe)).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !crate::wait(dbus.name_has_owner(name.try_into().unwrap())).unwrap() {
            assert!(Instant::now() < until, "the name is owned again");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(matches!(claim_on(name, None, None, connect), Claim::Handed));
        assert_eq!(requests.next(), Some(Request::default()));
    }

    /// A [`claim_live`] owner whose event loop never takes a request refuses it in time, so the
    /// later start runs alone and the loop passes the request by; one whose loop takes it
    /// answers, and the later start exits.
    #[test]
    fn a_live_owner_answers_once_its_loop_takes_the_request() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let address = bus.1.clone();
        let connect = move || crate::connect(zbus::connection::Builder::address(address.as_str()));
        let name = "org.example.Live";
        let within = Duration::from_secs(2);
        let Claim::First(requests) = claim_on(name, None, Some(within), connect.clone()) else {
            panic!("the first start owns the name");
        };
        requests.wake_with(|| {});
        let started = Instant::now();
        assert!(matches!(
            claim_on(name, None, Some(within), connect.clone()),
            Claim::Alone
        ));
        assert!(
            started.elapsed() < within,
            "refused before the start gives up"
        );
        assert_eq!(requests.next(), None, "the refused request is passed by");

        let taker = take_after(requests, Duration::ZERO);
        assert!(matches!(
            claim_on(name, None, Some(within), connect),
            Claim::Handed
        ));
        assert_eq!(taker.join().unwrap(), Some(Request::default()));
    }

    /// A thread that starts taking `requests` after `after`, as an event loop busy until then,
    /// and gives the first one it takes within 10 s.
    fn take_after(requests: Requests, after: Duration) -> std::thread::JoinHandle<Option<Request>> {
        std::thread::spawn(move || {
            std::thread::sleep(after);
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until {
                if let Some(r) = requests.next() {
                    return Some(r);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            None
        })
    }

    /// A [`claim_live`] owner whose program has not called [`Requests::wake_with`] yet answers a
    /// later start at once and keeps its request for the window it is about to open.
    #[test]
    fn a_live_owner_still_starting_answers_at_once_and_keeps_the_request() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let address = bus.1.clone();
        let connect = move || crate::connect(zbus::connection::Builder::address(address.as_str()));
        let name = "org.example.Starting";
        let within = Duration::from_secs(2);
        let Claim::First(requests) = claim_on(name, None, Some(within), connect.clone()) else {
            panic!("the first start owns the name");
        };
        let started = Instant::now();
        assert!(matches!(
            claim_on(name, None, Some(within), connect),
            Claim::Handed
        ));
        assert!(
            started.elapsed() < owner_wait(within) / 2,
            "answered without waiting for the loop"
        );
        requests.wake_with(|| {});
        assert_eq!(requests.next(), Some(Request::default()));
    }

    /// A [`claim_live`] owner stuck starting past [`STARTING`] (it never calls
    /// [`Requests::wake_with`]) refuses a later start, which then runs alone.
    #[test]
    fn an_owner_stuck_starting_past_the_bound_refuses_and_the_start_runs_alone() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let address = bus.1.clone();
        let connect = move || crate::connect(zbus::connection::Builder::address(address.as_str()));
        let name = "org.example.Stuck";
        let within = Duration::from_secs(2);
        let owner = connect().unwrap();
        let (tx, rx) = channel();
        let wake = Wake::default();
        let app = Application {
            tx,
            wake: wake.clone(),
            host_only: HostOnly::default(),
            live: Some(owner_wait(within)),
            starting_until: Instant::now(),
            answers: None,
        };
        zbus::block_on(async {
            crate::testbus::serve(&owner, path(name).as_str(), app).await;
            owner.request_name(name).await.unwrap();
        });
        assert!(matches!(
            claim_on(name, None, Some(within), connect),
            Claim::Alone
        ));
        let requests = Requests {
            rx,
            wake,
            answers: None,
        };
        assert_eq!(requests.next(), None, "the refused request is passed by");
    }

    /// A [`claim_live`] owner whose admission check takes `delay`.
    struct SlowCheck {
        app: Application,
        delay: Duration,
    }

    #[zbus::interface(name = "org.freedesktop.Application")]
    impl SlowCheck {
        async fn activate(
            &self,
            #[zbus(connection)] conn: &Connection,
            #[zbus(header)] header: Header<'_>,
            platform_data: HashMap<String, OwnedVariant>,
        ) -> zbus::fdo::Result<()> {
            async_io::Timer::after(self.delay).await;
            self.app.send(conn, &header, None, &platform_data).await
        }
    }

    /// A later start waits `within` from the owner's check, not from its call: an owner slow to
    /// check whose loop takes the request in time is handed it, and no second copy runs.
    #[test]
    fn a_start_waits_from_the_owner_s_check_not_from_its_call() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let address = bus.1.clone();
        let connect = move || crate::connect(zbus::connection::Builder::address(address.as_str()));
        let name = "org.example.SlowCheck";
        let (within, delay) = (Duration::from_secs(2), Duration::from_secs(1));
        let owner = connect().unwrap();
        let (tx, rx) = channel();
        let wake = Wake::default();
        let app = Application {
            tx,
            wake: wake.clone(),
            host_only: HostOnly::default(),
            live: Some(owner_wait(within)),
            starting_until: Instant::now() + STARTING,
            answers: None,
        };
        let requests = Requests {
            rx,
            wake,
            answers: None,
        };
        requests.wake_with(|| {});
        zbus::block_on(async {
            crate::testbus::serve(&owner, path(name).as_str(), SlowCheck { app, delay }).await;
            owner.request_name(name).await.unwrap();
        });
        let taker = take_after(requests, within + Duration::from_millis(300));
        assert!(matches!(
            claim_on(name, None, Some(within), connect),
            Claim::Handed
        ));
        assert_eq!(taker.join().unwrap(), Some(Request::default()));
    }

    /// Two later starts at once are both refused after one owner wait, not one after the other.
    #[test]
    fn a_live_owner_waits_for_two_starts_at_once() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let address = bus.1.clone();
        let connect = move || crate::connect(zbus::connection::Builder::address(address.as_str()));
        let name = "org.example.Twice";
        let within = Duration::from_secs(2);
        let Claim::First(requests) = claim_on(name, None, Some(within), connect.clone()) else {
            panic!("the first start owns the name");
        };
        requests.wake_with(|| {});
        let started = Instant::now();
        let starts: Vec<_> = (0..2)
            .map(|_| {
                let connect = connect.clone();
                std::thread::spawn(move || claim_on(name, None, Some(within), connect))
            })
            .collect();
        for start in starts {
            assert!(matches!(start.join().unwrap(), Claim::Alone));
        }
        assert!(
            started.elapsed() < owner_wait(within) * 3 / 2,
            "the owner waited for both together"
        );
        assert_eq!(requests.next(), None, "both requests are passed by");
    }

    /// A start of what a copy shows hands that copy its request. A copy started without handing
    /// queues for the name and takes it over once the first copy shows something else.
    #[test]
    fn a_start_hands_its_request_to_the_copy_showing_the_same_thing() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let address = bus.1.clone();
        let connect = move || crate::connect(zbus::connection::Builder::address(address.as_str()));
        let within = Duration::from_secs(2);
        let (a, b) = ("org.example.Shown.A", "org.example.Shown.B");
        let start = |name, hand| claim_shown_on(Some(name), hand, within, connect.clone());
        let Shown::First(first, mut first_shows) = start(a, true) else {
            panic!("the first start owns the name");
        };
        assert!(matches!(start(a, true), Shown::Handed));
        assert_eq!(first.next(), Some(Request::default()));

        let Shown::First(second, _second_shows) = start(a, false) else {
            panic!("a start that does not hand runs");
        };
        first_shows.show(Some(b));
        assert!(matches!(start(a, true), Shown::Handed));
        assert_eq!(
            second.next(),
            Some(Request::default()),
            "the queued copy took a over"
        );
        assert_eq!(first.next(), None);
        assert!(matches!(start(b, true), Shown::Handed));
        assert_eq!(first.next(), Some(Request::default()));
    }

    /// A copy whose window went refuses a start of what it showed at once, and the start opens a
    /// window of its own, which answers for the name once the first copy lets it go.
    #[test]
    fn a_start_runs_when_the_copy_showing_its_thing_has_gone() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let address = bus.1.clone();
        let connect = move || crate::connect(zbus::connection::Builder::address(address.as_str()));
        let within = Duration::from_secs(2);
        let a = "org.example.Shown.Gone";
        let start = |hand| claim_shown_on(Some(a), hand, within, connect.clone());
        let Shown::First(first, mut first_shows) = start(true) else {
            panic!("the first start owns the name");
        };
        first.gone();
        let started = Instant::now();
        let Shown::First(second, _second_shows) = start(true) else {
            panic!("a start runs when the window it named has gone");
        };
        assert!(started.elapsed() < within, "refused at once");
        assert_eq!(first.next(), None);
        first_shows.show(None);
        assert!(matches!(start(true), Shown::Handed));
        assert_eq!(second.next(), Some(Request::default()));
    }

    /// A call sent for a name the copy has let go of since, or after its window went, is refused.
    #[test]
    fn a_shown_owner_refuses_a_call_for_what_it_no_longer_shows() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (server, caller) = (connect(), connect());
        let answers = Answers::default();
        let (app, requests) = owner(Some(Duration::from_secs(2)), Some(answers.clone()));
        let (a, b) = (path("org.example.Shown.A"), path("org.example.Shown.B"));
        zbus::block_on(async {
            crate::testbus::serve(&server, a.as_str(), app.clone()).await;
            crate::testbus::serve(&server, b.as_str(), app).await;
        });
        lock(&answers).path = Some(b.clone());
        let to = server.unique_name().unwrap().to_string();
        let data = Handoff::default().platform_data();
        let activate = |at: &str| zbus::block_on(call(&caller, (&to, at, "Activate"), &(&data,)));
        assert!(
            activate(&a).is_err(),
            "a start for what the copy showed before"
        );
        assert!(activate(&b).is_ok());
        assert_eq!(requests.next(), Some(Request::default()));
        requests.gone();
        assert!(activate(&b).is_err(), "a window that went answers nothing");
        assert_eq!(requests.next(), None);
    }

    /// A start is queued while the copy's name is held, so a move cannot let the name go between
    /// the check and the queuing.
    #[test]
    fn a_shown_owner_queues_a_start_under_the_name_it_checked() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (server, caller) = (connect(), connect());
        let answers = Answers::default();
        let (app, requests) = owner(None, Some(answers.clone()));
        let (held, heard) = channel();
        let peek = answers.clone();
        requests.wake_with(move || {
            let _ = held.send(peek.try_lock().is_err());
        });
        let a = path("org.example.Shown.Held");
        zbus::block_on(crate::testbus::serve(&server, a.as_str(), app));
        lock(&answers).path = Some(a.clone());
        let to = server.unique_name().unwrap().to_string();
        let data = Handoff::default().platform_data();
        zbus::block_on(call(&caller, (&to, a.as_str(), "Activate"), &(&data,))).unwrap();
        assert_eq!(requests.next(), Some(Request::default()));
        let held: Vec<bool> = heard.try_iter().collect();
        assert_eq!(held, [true], "queued while the name was held");
    }

    /// A start queued for the place a window showed, taken after the window moved on, is refused
    /// at once, so the start opens a window of its own; one for the place it shows is taken.
    #[test]
    fn a_start_queued_before_a_move_is_refused_once_taken() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (server, caller) = (connect(), connect());
        let within = Duration::from_secs(5);
        let answers = Answers::default();
        let (app, requests) = owner(Some(within), Some(answers.clone()));
        let (queued, heard) = channel();
        requests.wake_with(move || {
            let _ = queued.send(());
        });
        let (a, b) = ("org.example.Shown.Left", "org.example.Shown.Now");
        zbus::block_on(crate::testbus::serve(&server, path(a).as_str(), app));
        let to = server.unique_name().unwrap().to_string();
        let start = || {
            let (caller, to) = (caller.clone(), to.clone());
            std::thread::spawn(move || {
                let data = Handoff::default().platform_data();
                let started = Instant::now();
                let at = path(a);
                let reply = zbus::block_on(call(&caller, (&to, &at, "Activate"), &(&data,)));
                (reply, started.elapsed())
            })
        };
        lock(&answers).path = Some(path(a));
        let refused = start();
        heard.recv().unwrap();
        lock(&answers).path = Some(path(b));
        assert_eq!(
            requests.next_for(Some(b)),
            None,
            "not taken by the moved window"
        );
        let (reply, took) = refused.join().unwrap();
        assert!(reply.is_err(), "the start runs alone");
        assert!(took < within / 2, "refused at once, took {took:?}");

        lock(&answers).path = Some(path(a));
        let taken = start();
        heard.recv().unwrap();
        assert_eq!(requests.next_for(Some(a)), Some(Request::default()));
        assert!(taken.join().unwrap().0.is_ok());
    }

    #[test]
    fn a_start_hands_nothing_to_a_sandboxed_owner() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let address = bus.1.clone();
        let connect = move || crate::connect(zbus::connection::Builder::address(address.as_str()));
        let name = "org.example.Shadowed";
        let Claim::First(requests) = claim_on(name, None, None, connect.clone()) else {
            panic!("the first start owns the name");
        };
        let sandboxed = crate::peer::tests::sandboxed_proc();
        let action = Some(("new".to_string(), Vec::new()));
        assert!(matches!(
            claim_in(name, action, None, connect.clone(), sandboxed.path()),
            Claim::Alone
        ));
        assert_eq!(requests.next(), None, "the owner heard nothing");
        assert!(matches!(claim_on(name, None, None, connect), Claim::Handed));
        assert_eq!(requests.next(), Some(Request::default()));
    }

    #[test]
    fn a_start_hands_its_request_to_the_owner_it_checked() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (checked, later, caller) = (connect(), connect(), connect());
        let name = "org.example.Moved";
        let serve = |conn: &Connection| {
            let (tx, rx) = channel();
            let app = Application {
                tx,
                wake: Wake::default(),
                host_only: HostOnly::default(),
                live: None,
                starting_until: Instant::now() + STARTING,
                answers: None,
            };
            zbus::block_on(crate::testbus::serve(conn, path(name).as_str(), app));
            rx
        };
        let (heard_checked, heard_later) = (serve(&checked), serve(&later));
        zbus::block_on(checked.request_name(name)).unwrap();
        let owner = crate::wait(crate::peer::owner(&caller, name)).unwrap();
        zbus::block_on(checked.release_name(name)).unwrap();
        zbus::block_on(later.request_name(name)).unwrap();
        hand(&caller, &owner, name, None, None).unwrap();
        assert_eq!(heard_checked.try_iter().count(), 1, "the checked owner");
        assert_eq!(heard_later.try_iter().count(), 0, "the name's next owner");
    }

    /// The compositor's `org.reprise.Tray`: after `delay`, a token named for the caller it is
    /// asked for, or none (an empty string) unless `mints`.
    struct Minter {
        mints: bool,
        delay: Duration,
    }

    #[zbus::interface(name = "org.reprise.Tray")]
    impl Minter {
        async fn activation_for(&self, caller: String) -> String {
            async_io::Timer::after(self.delay).await;
            if self.mints {
                format!("for {caller}")
            } else {
                String::new()
            }
        }
    }

    /// The tokens an Application hands on for `starts` sent to it in turn, with `minter` serving
    /// as the compositor, and the caller's name.
    fn handed(
        bus: &crate::testbus::Bus,
        minter: Minter,
        starts: &[Handoff],
    ) -> (Vec<Option<String>>, String) {
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (tray, server, caller) = (connect(), connect(), connect());
        let (tx, rx) = channel();
        let app = Application {
            tx,
            wake: Wake::default(),
            host_only: HostOnly::under(std::path::Path::new("/proc")),
            live: None,
            starting_until: Instant::now() + STARTING,
            answers: None,
        };
        let path = path("org.example.App");
        let server_name = server.unique_name().unwrap().to_string();
        let caller_name = caller.unique_name().unwrap().to_string();
        zbus::block_on(async {
            crate::testbus::serve(&tray, crate::tray::PATH, minter).await;
            tray.request_name(crate::tray::NAME).await.unwrap();
            crate::testbus::serve(&server, path.as_str(), app).await;
            let to = (server_name.as_str(), path.as_str(), "Activate");
            for handoff in starts {
                call(&caller, to, &(handoff.platform_data(),))
                    .await
                    .unwrap();
            }
        });
        (
            rx.try_iter()
                .map(|q: Queued| q.request.handoff.token)
                .collect(),
            caller_name,
        )
    }

    fn own() -> Handoff {
        Handoff {
            token: Some("own".into()),
            by_key: false,
        }
    }

    #[test]
    fn a_start_hands_on_the_token_the_compositor_mints_for_it_over_its_own() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let minter = Minter {
            mints: true,
            delay: Duration::ZERO,
        };
        let (tokens, caller) = handed(&bus, minter, &[Handoff::default(), own()]);
        let minted = Some(format!("for {caller}"));
        assert_eq!(tokens, [minted.clone(), minted]);
    }

    #[test]
    fn a_start_keeps_its_own_token_when_the_compositor_mints_none_in_time() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let none = Minter {
            mints: false,
            delay: Duration::ZERO,
        };
        let (tokens, _) = handed(&bus, none, &[own()]);
        assert_eq!(tokens, [Some("own".into())], "none minted");
        let late = Minter {
            mints: true,
            delay: MINT_WAIT * 3,
        };
        let start = Instant::now();
        let (tokens, _) = handed(&bus, late, &[own()]);
        assert_eq!(tokens, [Some("own".into())], "minted too late");
        assert!(
            start.elapsed() < MINT_WAIT * 2,
            "Activate answers within MINT_WAIT"
        );
    }

    #[test]
    fn a_sandboxed_peer_is_refused_every_application_method() {
        let Some(bus) = crate::peer::tests::bus() else {
            return;
        };
        let sandboxed = crate::peer::tests::sandboxed_proc();
        for member in ["Activate", "Open", "ActivateAction"] {
            let (reply, requests) = activated(&bus, sandboxed.path(), member);
            let refusal = reply.as_ref().err().and_then(crate::error::name);
            assert_eq!(
                refusal.as_deref(),
                Some("org.freedesktop.DBus.Error.AccessDenied"),
                "{member} answers AccessDenied"
            );
            assert_eq!(requests, [], "{member} hands nothing on");
            let (reply, requests) = activated(&bus, std::path::Path::new("/proc"), member);
            assert!(reply.is_ok(), "{member} from the host: {reply:?}");
            assert_eq!(
                requests.len(),
                1,
                "{member} from the host hands one request on"
            );
        }
    }
}
