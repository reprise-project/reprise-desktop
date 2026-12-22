//! The accept loop: clients from an [`Intake`], up to `max_viewers` at once, TLS security only,
//! each logged in through a [`Login`]; or connections reprise-login handed over, resumed over
//! kernel TLS. It reports who is connected.

#[cfg(test)]
mod reason_tests;
#[cfg(test)]
pub(crate) mod tests;

use crate::auth::{Login, Logins};
use crate::client;
use crate::clipboard::Cut;
use crate::console::{Console, Place};
use crate::control::{Client, Request, Status};
use crate::intake::{Admission, Arrival, Intake};
use crate::portal::Screen;
use crate::viewers::{Kick, LOGGING_IN_PER_IP, Refused, ViewerId, Viewers};
use ironrdp_pdu::nego::SecurityProtocol;
use ironrdp_pdu::rdp::server_error_info::ProtocolIndependentCode;
use ironrdp_server::{
    CliprdrServerFactory, CredentialValidator, DEFAULT_REDRAW_INTERVAL, ErrorInfo,
    GfxServerFactory, RdpServer, RdpServerDisplay, RdpServerInputHandler, ReplayStep, Resumed,
    SoundServerFactory,
};
use log::Level;
use reprisebus::remote::Refusal;
use repriseconf::remote::{RemoteDesktop, SecondClient};
use repriselogin::handover::{HandOver, Step};
use repriselogin::refusals::REPORT_EVERY;
use repriselogin::{RDP_HANDSHAKE, RDP_HELLO};
use reprisetls::cert::Identity;
use reprisetls::ktls::{self, KtlsStream};
use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::os::fd::AsFd;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

/// What follows a connection being shown the session, and what follows once its display and
/// input are dropped; each called once per connection shown it, so several may be at a time.
/// A connection that logs in but never gets its portal session never had the session, unless it
/// logged in to replace one that had.
pub trait Leave {
    fn arrived(&self) {}
    fn left(&self, why: End) -> impl Future<Output = ()>;
    /// Runs once as the server stops, before any connection is told to end.
    fn stopping(&self) -> impl Future<Output = ()> {
        std::future::ready(())
    }
    /// Whether this computer's own screen was unlocked, asked as lock mode's screens go.
    fn console_unlocked(&self) -> impl Future<Output = bool> {
        std::future::ready(false)
    }
}

/// Why a connection shown the session ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The client closed it, was disconnected or kicked, or the network dropped.
    Left,
    /// The screen it showed went away; a client that reconnects is shown the screen now there.
    ScreenGone,
    /// It was shown lock mode's virtual screens, however it ended: this computer's screen is
    /// locked for lock mode, so leaving never locks it.
    LockMode,
}

/// Marked by a connection's display when it is granted lock mode's screens or the screen it shows
/// goes, before the connection ends; it hands the display the run a replacing login took over.
#[derive(Clone, Default)]
pub struct Ending(Arc<Marks>);

#[derive(Default)]
struct Marks {
    state: AtomicU8,
    /// Set once a lock-mode grant's screens all went; [`run`] then ends the connection.
    gone: Flag,
    /// Set once [`run`] leaves the end to the display, whose updates then end.
    released: Flag,
    /// Set once the display's updates ended after [`Marks::released`].
    display_ended: Flag,
    clipboard: Cut,
    /// The place in the console's run this connection took over as it logged in.
    taken_over: Mutex<Option<Place>>,
    /// Whether logging in ends every other connection, its run of viewers going on with this one;
    /// fixed as the connection arrives.
    replaces: bool,
}

/// A flag set once and waited for.
struct Flag(watch::Sender<bool>);

impl Default for Flag {
    fn default() -> Flag {
        Flag(watch::Sender::new(false))
    }
}

impl Flag {
    fn set(&self) {
        self.0.send_replace(true);
    }

    async fn wait(&self) {
        let _ = self.0.subscribe().wait_for(|set| *set).await;
    }

    fn is_set(&self) -> bool {
        *self.0.borrow()
    }
}

const SCREEN_GONE: u8 = 1;
const LOCK_MODE: u8 = 2;

impl Ending {
    pub fn new(replaces: bool) -> Ending {
        Ending(Arc::new(Marks {
            replaces,
            ..Marks::default()
        }))
    }

    pub fn replaces(&self) -> bool {
        self.0.replaces
    }

    pub fn screen_gone(&self) {
        let was = self.0.state.fetch_max(SCREEN_GONE, Ordering::AcqRel);
        if was == LOCK_MODE {
            self.0.gone.set();
        }
    }

    /// The screens went and were shared again under the live connection, so it no longer ends
    /// as [`End::ScreenGone`]. Lock mode stays marked.
    pub fn screen_back(&self) {
        let state = &self.0.state;
        let _ = state.compare_exchange(SCREEN_GONE, 0, Ordering::AcqRel, Ordering::Acquire);
    }

    /// The clipboard bridge of this connection, stopped as lock mode's screens go.
    pub fn clipboard(&self) -> Cut {
        self.0.clipboard.clone()
    }

    /// Whether a lock-mode grant's screens all went; their streams' receivers close after this.
    pub(crate) fn is_gone(&self) -> bool {
        self.0.gone.is_set()
    }

    /// Until [`run`] leaves the end of a lock-mode grant whose screens went to the display.
    pub async fn released(&self) {
        self.0.released.wait().await;
    }

    pub(crate) fn release(&self) {
        self.0.released.set();
    }

    pub(crate) fn display_ended(&self) {
        self.0.display_ended.set();
    }

    pub(crate) fn has_display_ended(&self) -> bool {
        self.0.display_ended.is_set()
    }

    pub(crate) fn took_over(&self, place: Option<Place>) {
        *self.0.taken_over.lock().unwrap() = place;
    }

    /// The place in the console's run this connection took over as it logged in, once.
    pub fn taken_over(&self) -> Option<Place> {
        self.0.taken_over.lock().unwrap().take()
    }

    /// Marks a grant of lock mode's screens, true if it was one: a grant to a run that `locks`
    /// the console, every stream cast from a virtual output.
    pub fn granted(&self, locks: bool, screens: &[Screen]) -> bool {
        let lock_mode = locks && !screens.is_empty() && screens.iter().all(|s| s.virtual_output);
        if lock_mode {
            self.0.state.fetch_max(LOCK_MODE, Ordering::AcqRel);
        }
        lock_mode
    }

    pub(crate) fn end(&self) -> End {
        match self.0.state.load(Ordering::Acquire) {
            LOCK_MODE => End::LockMode,
            SCREEN_GONE => End::ScreenGone,
            _ => End::Left,
        }
    }
}

/// The accept loop's settings and its links to the bus.
pub struct Server<L> {
    /// None for a server that takes only hand-overs, which arrive past their TLS.
    pub identity: Option<watch::Receiver<Identity>>,
    pub user: String,
    /// Its `clients` are kept here.
    pub status: watch::Sender<Status>,
    /// Its `max_viewers` is read as each connection arrives.
    pub config: watch::Receiver<RemoteDesktop>,
    /// Ends connected clients' sessions.
    pub disconnect: mpsc::UnboundedReceiver<Request>,
    pub leave: L,
    /// The run of viewers a replacing login takes over.
    pub console: Console,
    /// Every connection with a place, kept here and read by the stop.
    pub viewers: Rc<RefCell<Viewers>>,
}

/// Sent by a connection's display once its portal session is granted and its input is served.
#[cfg_attr(test, derive(Default))]
pub struct Shown(watch::Sender<bool>);

impl Shown {
    pub fn send(self) {
        self.0.send_replace(true);
    }

    /// True once sent; closed with it false if the display goes first.
    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.0.subscribe()
    }
}

/// Until `shown` is sent; whether it was.
pub async fn shown(mut shown: watch::Receiver<bool>) -> bool {
    shown.wait_for(|s| *s).await.is_ok()
}

/// What serves one connection: a display, an input handler, maybe a graphics pipeline, maybe a
/// clipboard, maybe sound, and the handler of its client's setup, whose layout the display reads.
pub type Handlers<D, I> = (
    D,
    I,
    Option<Box<dyn GfxServerFactory>>,
    Option<Box<dyn CliprdrServerFactory>>,
    Option<Box<dyn SoundServerFactory>>,
    client::Handler,
);

/// How long a shutdown waits for the clients told of it to leave and the default sound output to
/// come back; logind gives every delay lock 5 s unless set otherwise.
const SHUTDOWN_HOLD: Duration = Duration::from_secs(4);
/// WirePlumber writes its state file 1 s after a change, the default output included.
const WIREPLUMBER_SAVES: Duration = Duration::from_millis(1500);

/// Serve clients from `intake` through `logins` and `handlers`, closing one past `max_viewers`
/// (one more under `"replace"`) or in back-off. `stop` runs [`Leave::stopping`] and ends them all.
pub async fn serve<D, I, L>(
    mut server: Server<L>,
    mut intake: impl Intake,
    logins: impl Logins,
    mut handlers: impl FnMut(Shown, Ending) -> Handlers<D, I>,
    stop: impl Future<Output = ()>,
) where
    D: RdpServerDisplay + 'static,
    I: RdpServerInputHandler + 'static,
    L: Leave + 'static,
{
    let shared = Rc::new(Shared {
        user: server.user,
        status: server.status,
        leave: server.leave,
        viewers: server.viewers,
        console: server.console,
    });
    let (alive, mut all_closed) = mpsc::channel::<Infallible>(1);
    tokio::pin!(stop);
    // No timer runs until a refusal starts a minute of them.
    let report_due = || async {
        logins.first_refusal().await;
        tokio::time::sleep(REPORT_EVERY).await;
    };
    let report = report_due();
    tokio::pin!(report);
    loop {
        tokio::select! {
            () = &mut stop => break,
            () = &mut report => {
                if let Some(line) = logins.refusals_report() {
                    log::info!("{line}");
                }
                report.set(report_due());
            }
            Some(request) = server.disconnect.recv() => answer(&shared, request),
            arrival = intake.next() => {
                let (incoming, peer, admission) = match arrival {
                    Arrival::Connection { stream, peer, admission } => {
                        let Some(identity) = &server.identity else {
                            logins.refused(Level::Info, peer, "hand-overs only", "closed; this server takes only hand-overs");
                            continue;
                        };
                        let allow_256_bit = server.config.borrow().allow_256_bit_key_exchange;
                        let tls = identity.borrow().acceptor(allow_256_bit);
                        (Incoming::Fresh(stream, tls), peer, admission)
                    }
                    Arrival::Moved => {
                        shared.viewers.borrow_mut().kick_all(Kick::PortChanged);
                        continue;
                    }
                    Arrival::HandedOver { tcp, handover } => {
                        let (peer, user) = (handover.peer, handover.user.clone());
                        match resume(tcp, *handover) {
                            Ok(incoming) => (incoming, peer, Admission::HandedOver { user }),
                            Err(e) => {
                                log::warn!("{peer}: closed; the handed-over socket: {e}");
                                continue;
                            }
                        }
                    }
                };
                let backoff = logins.backoff(peer.ip());
                if !backoff.is_zero() {
                    let ip = peer.ip();
                    let left = backoff.as_secs_f32().ceil();
                    logins.refused(Level::Info, peer, "backed off", format_args!("closed; {ip} has {left} s of back-off left after failed logins"));
                    shared.refused(peer, Refusal::BackedOff);
                    continue;
                }
                if logins.paused() {
                    logins.refused(Level::Info, peer, "paused", "closed; logins are paused after repeated failures");
                    shared.refused(peer, Refusal::Paused);
                    continue;
                }
                let (max, second) = {
                    let config = server.config.borrow();
                    (config.max_viewers, config.second_client)
                };
                let replaces = second == SecondClient::Replace;
                let joined = shared.viewers.borrow_mut().join(peer, max + usize::from(replaces));
                let (id, kicked) = match joined {
                    Ok(joined) => joined,
                    Err(Refused::Full) => {
                        let n = shared.viewers.borrow().len();
                        logins.refused(Level::Info, peer, "full", format_args!("closed; {n} viewers are connected"));
                        shared.refused(peer, Refusal::Full);
                        continue;
                    }
                    Err(Refused::LoggingIn(place)) => {
                        logins.refused(Level::Info, peer, "logging in", format_args!("closed; {place} has {LOGGING_IN_PER_IP} connections logging in"));
                        shared.refused(peer, Refusal::LoggingIn);
                        continue;
                    }
                };
                let check = logins.check(peer, admission);
                let (shown, on_shown) = watch::channel(false);
                let ending = Ending::new(replaces);
                let tls = match &incoming {
                    Incoming::Fresh(_, tls) => Some(tls.clone()),
                    Incoming::Resumed { .. } => None,
                };
                let handled = handlers(Shown(shown), ending.clone());
                let rdp = connection_server(incoming.local_addr(), tls, handled, check.clone());
                let viewer = Viewer { id, peer, kicked, ending, alive: alive.clone() };
                let shared = shared.clone();
                match incoming {
                    Incoming::Fresh(stream, _) => tokio::task::spawn_local(run(
                        rdp, stream, None, viewer, check, on_shown, shared,
                    )),
                    Incoming::Resumed { stream, resumed, .. } => tokio::task::spawn_local(run(
                        rdp, stream, Some(resumed), viewer, check, on_shown, shared,
                    )),
                };
            }
        }
    }
    log::info!("stopping");
    // Closed before the drain, so a hand-over sent from now on goes to the next server.
    drop(intake);
    shared.leave.stopping().await;
    // A session end queued as the stop came still tells its clients they logged off.
    while let Ok(request) = server.disconnect.try_recv() {
        answer(&shared, request);
    }
    shared.viewers.borrow_mut().kick_all(Kick::Stopped);
    drop(alive);
    let _ = all_closed.recv().await;
}

fn answer<L>(shared: &Shared<L>, request: Request) {
    let mut viewers = shared.viewers.borrow_mut();
    match request {
        Request::All => viewers.kick_all(Kick::Asked),
        Request::SessionEnding => viewers.kick_all(Kick::LoggedOff),
        Request::ShuttingDown(delay) => {
            let served = !viewers.is_empty();
            viewers.kick_all(Kick::LoggedOff);
            let mut status = shared.status.subscribe();
            tokio::task::spawn_local(async move {
                let gone = async {
                    let _ = status.wait_for(|s| s.clients.is_empty()).await;
                    // The last listener's sound sink gives the default output back on a thread
                    // of its own, and WirePlumber keeps that a second later.
                    let _ = tokio::task::spawn_blocking(crate::sink::settle).await;
                    if served {
                        tokio::time::sleep(WIREPLUMBER_SAVES).await;
                    }
                };
                let _ = tokio::time::timeout(SHUTDOWN_HOLD, gone).await;
                drop(delay);
            });
        }
        Request::Client(address, reply) => {
            let _ = reply.send(viewers.kick(&address, Kick::Asked));
        }
    }
}

/// The largest message a client may send on a dynamic channel without a limit of its own (Echo;
/// EGFX has one). DRDYNVC reassembly is bounded at this plus one static channel chunk.
const MAX_DYNAMIC_MESSAGE: usize = 1024 * 1024;
/// The server's own bound on a login, past where [`login_expired`] ends one.
const NEGOTIATION_BACKSTOP: Duration = Duration::from_secs(300);

/// The server of one connection at `local`: under `tls`, else past a TLS another process ran,
/// with `handlers` and logging in through `check`.
fn connection_server<D, I>(
    local: SocketAddr,
    tls: Option<tokio_rustls::TlsAcceptor>,
    (display, input, gfx, clipboard, sound, client): Handlers<D, I>,
    check: Arc<dyn CredentialValidator>,
) -> RdpServer
where
    D: RdpServerDisplay + 'static,
    I: RdpServerInputHandler + 'static,
{
    let builder = RdpServer::builder().with_addr(local);
    let builder = match tls {
        Some(tls) => builder.with_tls(tls),
        None => builder.with_no_security(),
    };
    let mut server = builder
        .with_input_handler(input)
        .with_display_handler(display)
        .with_credential_validator(Some(check))
        .with_gfx_factory(gfx)
        .with_cliprdr_factory(clipboard)
        .with_sound_factory(sound)
        .with_honor_client_desktop_size(Some(client::LARGEST))
        .with_honor_client_monitor_layout(true)
        .with_connection_handler(Some(Box::new(client)))
        .with_max_dynamic_channel_message_size(MAX_DYNAMIC_MESSAGE)
        .with_negotiation_timeout(NEGOTIATION_BACKSTOP)
        .build();
    server.enable_redraw_pacing(DEFAULT_REDRAW_INTERVAL);
    server
}

/// A connection to serve: one accepted here, under the server's TLS, or one handed over past its
/// TLS with the accept another process ran.
enum Incoming {
    Fresh(TcpStream, tokio_rustls::TlsAcceptor),
    Resumed {
        stream: Box<KtlsStream>,
        local: SocketAddr,
        resumed: Resumed,
    },
}

impl Incoming {
    fn local_addr(&self) -> SocketAddr {
        match self {
            Incoming::Fresh(stream, _) => (stream.local_addr()).unwrap_or(([0, 0, 0, 0], 0).into()),
            Incoming::Resumed { local, .. } => *local,
        }
    }
}

/// A handed-over connection as [`run`] takes it: its socket, whose TLS the kernel already
/// carries, and the accept to replay. A socket another server took first and used is refused.
fn resume(tcp: std::net::TcpStream, handover: HandOver) -> io::Result<Incoming> {
    ktls::check_untouched(tcp.as_fd(), &handover.tls)?;
    tcp.set_nonblocking(true)?;
    let tcp = TcpStream::from_std(tcp)?;
    let local = tcp.local_addr()?;
    let HandOver {
        security,
        steps,
        tls,
        ..
    } = handover;
    let resumed = Resumed {
        security: SecurityProtocol::from_bits_truncate(security),
        steps: steps.into_iter().map(replay_step).collect(),
    };
    let stream = Box::new(KtlsStream::new(tcp, tls));
    Ok(Incoming::Resumed {
        stream,
        local,
        resumed,
    })
}

fn replay_step(step: Step) -> ReplayStep {
    match step {
        Step::Pdu {
            mut input,
            mut output,
        } => ReplayStep::Pdu {
            input: std::mem::take(&mut *input),
            output: std::mem::take(&mut *output),
        },
        Step::SecurityUpgradeDone => ReplayStep::SecurityUpgradeDone,
        Step::CredsspDone { user } => ReplayStep::CredsspDone {
            username: user,
            domain: None,
        },
    }
}

/// What every connection of one [`serve`] shares.
struct Shared<L> {
    user: String,
    status: watch::Sender<Status>,
    leave: L,
    viewers: Rc<RefCell<Viewers>>,
    console: Console,
}

impl<L> Shared<L> {
    /// Puts `peer` turned away for `why` in the status as the last refusal.
    fn refused(&self, peer: SocketAddr, why: Refusal) {
        let at = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let refused = reprisebus::remote::Refused {
            address: peer.ip().to_canonical().to_string(),
            at,
            why,
        };
        self.status.send_if_modified(|s| {
            let changed = s.last_refused.as_ref() != Some(&refused);
            s.last_refused = Some(refused);
            changed
        });
    }

    /// Frees `viewer`'s place and takes it off `clients`. Only the first call does anything: a
    /// later viewer may have the same address.
    fn forget(&self, id: ViewerId, peer: SocketAddr) {
        if !self.viewers.borrow_mut().leave(id) {
            return;
        }
        let address = peer.to_string();
        self.status.send_if_modified(|s| {
            let had = s.clients.len();
            s.clients.retain(|c| c.address != address);
            s.clients.len() != had
        });
    }
}

/// One connection's place among the viewers.
struct Viewer {
    id: ViewerId,
    peer: SocketAddr,
    kicked: oneshot::Receiver<Kick>,
    ending: Ending,
    /// Held until the connection has closed; [`serve`] waits for every one as it stops.
    alive: mpsc::Sender<Infallible>,
}

/// Runs one connection from its first byte, or from the end of `resumed`'s replay.
async fn run<L: Leave + 'static, C: Login, S>(
    mut server: RdpServer,
    stream: S,
    resumed: Option<Resumed>,
    viewer: Viewer,
    check: Arc<C>,
    on_shown: watch::Receiver<bool>,
    shared: Rc<Shared<L>>,
) where
    S: AsyncRead + AsyncWrite + Send + Sync + Unpin,
{
    let Viewer {
        id,
        peer,
        kicked,
        ending,
        alive,
    } = viewer;
    log::debug!("{peer}: connected");
    let arrived = Rc::new(Cell::new(false));
    let _unwound = Unwound {
        shared: shared.clone(),
        arrived: arrived.clone(),
        id,
        peer,
    };
    let seen = Arc::new(Mutex::new(Seen::default()));
    let closing = Arc::new(Flag::default());
    let stream = Recorded {
        inner: stream,
        seen: seen.clone(),
        closing: closing.clone(),
    };
    let arrive = || {
        shared.viewers.borrow_mut().shown(id);
        shared.leave.arrived();
        arrived.set(true);
    };
    let present = async {
        check.logged_in().await;
        shared.viewers.borrow_mut().logged_in(id);
        if ending.replaces() {
            ending.took_over(shared.console.take_over());
            let ended = shared.viewers.borrow_mut().kick_others(id, Kick::Replaced);
            // Arrived before the shown ones it ended leave, so the last of them does not lock
            // the session.
            if ended > 0 {
                arrive();
            }
        }
        let since = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        shared.status.send_modify(|s| {
            s.clients.push(Client {
                address: peer.to_string(),
                user: shared.user.clone(),
                since,
            })
        });
        if shown(on_shown).await && !arrived.get() {
            arrive();
        }
        std::future::pending::<Infallible>().await
    };
    let told = server.error_info_disconnect_handle();
    let mut stopped = false;
    let ended = {
        let connection = async {
            match resumed {
                Some(resumed) => server.run_connection_resumed(stream, resumed).await,
                None => server.run_connection(stream).await,
            }
        };
        tokio::pin!(connection);
        tokio::select! {
        biased;
        ended = &mut connection => Some(ended),
        Ok(kick) = kicked => {
            match kick {
                Kick::Asked => log::info!("{peer}: disconnected by request"),
                Kick::PortChanged => log::info!("{peer}: disconnected; the port changed"),
                Kick::Stopped => log::info!("{peer}: disconnected; the server is stopping"),
                Kick::Replaced => log::info!("{peer}: disconnected; another client logged in"),
                Kick::LoggedOff => log::info!("{peer}: disconnected; the session logged off"),
            }
            shared.forget(id, peer);
            let why = told_for(kick);
            tell_and_end(connection.as_mut(), &closing, why, |why| drop(told.disconnect(why))).await;
            stopped = kick == Kick::Stopped;
            None
        }
        expired = login_expired(&*check, &seen) => {
            check.refused(Level::Warn, peer, "deadline", format_args!("dropped; {expired}"));
            shared.refused(peer, check.refusal().unwrap_or(Refusal::TimedOut));
            check.expired();
            None
        }
        () = ending.0.gone.wait() => {
            let tell = |why| drop(told.disconnect(why));
            match lock_mode_gone(connection.as_mut(), &closing, &ending, &shared.leave, tell).await {
                LockModeEnd::Ended(ended) => Some(ended),
                LockModeEnd::TookOver => {
                    log::info!("{peer}: disconnected; the console was unlocked");
                    None
                }
                LockModeEnd::NotClosed => {
                    log::info!("{peer}: dropped; the client did not close in time");
                    None
                }
                LockModeEnd::NotEnded => {
                    log::info!("{peer}: dropped; lock mode's display did not end it in time");
                    None
                }
            }
        }
        never = present => match never {},
        }
    };
    shared.forget(id, peer);
    drop(alive);
    if let Some(ended) = ended {
        if !check.accepted() {
            let refuses_tls = seen.lock().unwrap().refuses_tls();
            let why = check.refusal().or(refuses_tls.then_some(Refusal::Nla));
            if let Some(why) = why {
                shared.refused(peer, why);
            }
            match (refuses_tls, ended) {
                (true, _) => check.refused(
                    Level::Warn,
                    peer,
                    "NLA or RDP security",
                    "refused: the client requires NLA or RDP security; choose TLS security in its settings",
                ),
                (false, Ok(())) => check.refused(Level::Info, peer, "closed", "closed before logging in"),
                (false, Err(e)) => check.refused(
                    Level::Info,
                    peer,
                    "closed",
                    format_args!("closed before logging in: {}", e.report()),
                ),
            }
            return;
        }
        match ended {
            Ok(()) => log::info!("{peer}: disconnected"),
            Err(e) => log::info!("{peer}: disconnected: {}", e.report()),
        }
    }
    // A stop has locked already, through `Leave::stopping`.
    if stopped {
        return;
    }
    if arrived.replace(false) {
        drop(server);
        shared.leave.left(ending.end()).await;
    } else if check.accepted() {
        log::info!("{peer}: left without being shown the session; it stays as it was");
    }
}

/// Forgets the viewer however its task ends, and runs `left` for an arrived one that panicked.
struct Unwound<L: Leave + 'static> {
    shared: Rc<Shared<L>>,
    /// Set from `arrived` until `left` is called, so each arrival has one leave.
    arrived: Rc<Cell<bool>>,
    id: ViewerId,
    peer: SocketAddr,
}

impl<L: Leave + 'static> Drop for Unwound<L> {
    fn drop(&mut self) {
        self.shared.forget(self.id, self.peer);
        if std::thread::panicking() && self.arrived.replace(false) {
            let shared = self.shared.clone();
            tokio::task::spawn_local(async move { shared.leave.left(End::Left).await });
        }
    }
}

/// What a kicked client is told. A client told nothing takes the closed socket for a network
/// failure and reconnects with its saved password; Remmina does within a second. FreeRDP names
/// a stop "initiated by an administrative tool on the server".
fn told_for(kick: Kick) -> ErrorInfo {
    let code = match kick {
        Kick::Asked | Kick::PortChanged => ProtocolIndependentCode::RpcInitiatedDisconnectByuser,
        Kick::Stopped => ProtocolIndependentCode::RpcInitiatedDisconnect,
        Kick::Replaced => ProtocolIndependentCode::DisconnectedByOtherconnection,
        Kick::LoggedOff => ProtocolIndependentCode::LogoffByUser,
    };
    ErrorInfo::ProtocolIndependentCode(code)
}

/// How [`lock_mode_gone`] ended a connection.
enum LockModeEnd<T> {
    /// Its display ended the updates and the connection closed.
    Ended(T),
    /// The console was unlocked; the client was told [`TOOK_OVER`].
    TookOver,
    /// Its display ended the updates; the connection had not closed by [`run_told`]'s end.
    NotClosed,
    /// Its display had not ended the updates within [`TOLD`].
    NotEnded,
}

/// Ends a connection whose lock-mode grant's screens all went, its clipboard cut first: told
/// [`TOOK_OVER`] if `leave` finds the console unlocked, else ended by its display, as
/// [`run_told`] runs it.
async fn lock_mode_gone<F: Future>(
    connection: Pin<&mut F>,
    closing: &Flag,
    ending: &Ending,
    leave: &impl Leave,
    tell: impl FnOnce(ErrorInfo),
) -> LockModeEnd<F::Output> {
    ending.0.clipboard.cut();
    if leave.console_unlocked().await {
        tell_and_end(connection, closing, TOOK_OVER, tell).await;
        return LockModeEnd::TookOver;
    }
    ending.release();
    match run_told(connection, closing).await {
        Some(ended) => LockModeEnd::Ended(ended),
        None if ending.has_display_ended() => LockModeEnd::NotClosed,
        None => LockModeEnd::NotEnded,
    }
}

/// What a client is told when this computer's own screen was unlocked, so it does not
/// reconnect and lock the screen again.
const TOOK_OVER: ErrorInfo =
    ErrorInfo::ProtocolIndependentCode(ProtocolIndependentCode::DisconnectedByOtherconnection);

/// How long a kicked connection may take to send its [`told_for`] and close, or start closing.
/// One still logging in is not told; it is closed when this runs out.
const TOLD: Duration = Duration::from_secs(2);

/// How long a connection whose server shut its side of the stream runs on: IronRDP then waits 5 s
/// for the client to close.
const CLOSE_WAIT: Duration = Duration::from_secs(6);

/// Passes `why` to `tell` for the server to send, then runs `connection` as [`run_told`] does.
async fn tell_and_end(
    connection: Pin<&mut impl Future>,
    closing: &Flag,
    why: ErrorInfo,
    tell: impl FnOnce(ErrorInfo),
) {
    tell(why);
    run_told(connection, closing).await;
}

/// Runs `connection` for [`TOLD`], and for [`CLOSE_WAIT`] from when `closing` is set within it;
/// None if it has not ended by then.
async fn run_told<F: Future>(mut connection: Pin<&mut F>, closing: &Flag) -> Option<F::Output> {
    let told = tokio::time::timeout(TOLD, async {
        tokio::select! {
            biased;
            ended = &mut connection => Some(ended),
            () = closing.wait() => None,
        }
    });
    match told.await {
        Ok(Some(ended)) => Some(ended),
        Ok(None) => tokio::time::timeout(CLOSE_WAIT, connection).await.ok(),
        Err(_) => None,
    }
}

/// Ends once [`RDP_HELLO`] has passed with no TLS ClientHello seen, or [`RDP_HANDSHAKE`] since
/// it, and no check is in flight, unless the connection has logged in.
async fn login_expired(check: &impl Login, seen: &Mutex<Seen>) -> Expired {
    tokio::time::sleep(RDP_HELLO).await;
    let expired = loop {
        let Some(at) = seen.lock().unwrap().hello else {
            break Expired::NoHello;
        };
        if Instant::now() >= at + RDP_HANDSHAKE {
            break Expired::NoLogin;
        }
        tokio::time::sleep_until(at + RDP_HANDSHAKE).await;
    };
    if check.settled().await {
        std::future::pending::<()>().await;
    }
    expired
}

/// Why a connection's login time ran out.
enum Expired {
    NoHello,
    NoLogin,
}

impl fmt::Display for Expired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Expired::NoHello => {
                write!(f, "no TLS ClientHello within {} s", RDP_HELLO.as_secs())
            }
            Expired::NoLogin => write!(
                f,
                "no login within {} s of its TLS ClientHello",
                RDP_HANDSHAKE.as_secs()
            ),
        }
    }
}

const SSL: u32 = 0x1;
const HYBRID: u32 = 0x2;
const HYBRID_EX: u32 = 0x8;
/// Enough of the stream to hold an X.224 Connection Request with a cookie.
const HEAD: usize = 512;
/// RDP_NEG_CORRELATION_INFO (MS-RDPBCGR 2.2.1.1.2), which may follow the RDP_NEG_REQ, opens with
/// these bytes: its type, flags and length (36).
const CORRELATION_INFO: [u8; 4] = [6, 0, 36, 0];
/// The content type of a TLS handshake record (RFC 8446 5.1), which opens a ClientHello.
const TLS_HANDSHAKE: u8 = 0x16;

/// The start of what a client sent, how much it sent in all and when its TLS ClientHello began.
#[derive(Default)]
struct Seen {
    head: Vec<u8>,
    total: usize,
    hello: Option<Instant>,
}

impl Seen {
    fn read(&mut self, read: &[u8]) {
        self.total += read.len();
        let room = HEAD.saturating_sub(self.head.len()).min(read.len());
        self.head.extend_from_slice(&read[..room]);
        if room > 0
            && self.hello.is_none()
            && let Some((_, len)) = self.request()
            && self.head.get(len) == Some(&TLS_HANDSHAKE)
        {
            self.hello = Some(Instant::now());
        }
    }

    /// The `requestedProtocols` of the X.224 Connection Request that opens the stream (MS-RDPBCGR
    /// 2.2.1.1), and the request's length.
    fn request(&self) -> Option<(u32, usize)> {
        let h = &self.head;
        let len = usize::from(u16::from_be_bytes([*h.get(2)?, *h.get(3)?]));
        if h.first() != Some(&3) || h.get(5) != Some(&0xE0) || h.len() < len || len < 11 {
            return None;
        }
        let correlated = len >= 19 + 36 && h[len - 36..][..4] == CORRELATION_INFO;
        let end = if correlated { len - 36 } else { len };
        let neg = &h[end - 8..end];
        if end < 19 || neg[0] != 1 || neg[2..4] != [8, 0] {
            return Some((0, len));
        }
        Some((u32::from_le_bytes([neg[4], neg[5], neg[6], neg[7]]), len))
    }

    /// The client asked for no TLS, or asked for NLA and sent nothing once TLS was chosen.
    fn refuses_tls(&self) -> bool {
        self.request().is_some_and(|(protocols, len)| {
            protocols & SSL == 0 || (protocols & (HYBRID | HYBRID_EX) != 0 && self.total == len)
        })
    }
}

/// A client stream that keeps a [`Seen`] of what it reads.
struct Recorded<S> {
    inner: S,
    seen: Arc<Mutex<Seen>>,
    /// Set once the server shuts its side of the stream.
    closing: Arc<Flag>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Recorded<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = polled {
            self.seen.lock().unwrap().read(&buf.filled()[before..]);
        }
        polled
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Recorded<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.closing.set();
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}
