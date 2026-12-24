//! The `org.bluez.obex.Agent1` obexd asks before it takes a pushed file, registered while
//! `[bluetooth] receive_files` is on. docs/security.md covers what it refuses and where files go.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::stream::StreamExt;
use zbus::message::Header;
use zbus::{Connection, ObjectPath, OwnedObjectPath, OwnedVariant};

use super::bus::{Poster, SET_TIMEOUT, error_of, present};
use super::{BzMsg, Cmd, Objects, Offer, Props, Transfer, device_at, label};
use reprisebus::prop;
use reprisekit::tr;

pub const NAME: &str = "org.bluez.obex";
pub const PATH: &str = "/reprise/bluetooth/obex";
const MANAGER_PATH: &str = "/org/bluez/obex";
const MANAGER_IFACE: &str = "org.bluez.obex.AgentManager1";
const TRANSFER_IFACE: &str = "org.bluez.obex.Transfer1";
const SESSION_IFACE: &str = "org.bluez.obex.Session1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

/// obexd stops waiting after 60 s and then takes the file into its own folder, so an unanswered
/// offer is refused before that.
const ANSWER_WITHIN: Duration = Duration::from_secs(50);

/// The tray follows a transfer no more often.
const TELL_EVERY: Duration = Duration::from_secs(1);

/// Every refusal is `Rejected`: obexd reads any other error, `Canceled` included, as no answer
/// and saves the file in its own folder.
#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.bluez.obex.Error")]
enum Error {
    Rejected(String),
}

impl From<zbus::Error> for Error {
    fn from(e: zbus::Error) -> Error {
        Error::Rejected(e.to_string())
    }
}

#[derive(Clone, Debug)]
struct Accepted {
    /// Where obexd writes it.
    incoming: PathBuf,
    /// The name the device gave it.
    name: String,
    sender: String,
    size: Option<u64>,
    got: u64,
    /// Kept until the file is in Downloads or gone ([`Shared::ended`]).
    _open: async_channel::Sender<()>,
}

struct Shared {
    /// By transfer path.
    accepted: Mutex<BTreeMap<String, Accepted>>,
    /// None once the program quits, which accepts nothing more.
    open: Mutex<Option<async_channel::Sender<()>>>,
    /// Closes with the last file under way, once `open` is taken.
    ended: async_channel::Receiver<()>,
    told: Mutex<Option<Instant>>,
    /// obexd's `Cancel` names no transfer, and it may ask again before a cancelled prompt closed.
    waiting: Mutex<Option<String>>,
    receiving: AtomicBool,
    /// A `RegisterAgent` is out; the obexd it starts is not a restarted one.
    registering: AtomicBool,
    /// The obexd the agent is registered with, by unique name.
    registered: Mutex<Option<String>>,
}

impl Shared {
    fn new() -> Shared {
        let (open, ended) = async_channel::bounded(1);
        Shared {
            accepted: Mutex::default(),
            open: Mutex::new(Some(open)),
            ended,
            told: Mutex::default(),
            waiting: Mutex::default(),
            receiving: AtomicBool::default(),
            registering: AtomicBool::default(),
            registered: Mutex::default(),
        }
    }

    fn tell(&self, poster: &Poster) {
        let list = (lock(&self.accepted).iter())
            .map(|(path, a)| Transfer {
                path: path.clone(),
                name: a.name.clone(),
                size: a.size,
                got: a.got,
            })
            .collect();
        poster.post(BzMsg::Receiving(list));
    }

    fn close_offer(&self, poster: &Poster) {
        if let Some(t) = lock(&self.waiting).clone() {
            poster.post(BzMsg::OfferGone(t));
        }
    }

    fn take(&self, transfer: &str, poster: &Poster) -> Option<Accepted> {
        let a = lock(&self.accepted).remove(transfer)?;
        self.tell(poster);
        Some(a)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

struct Agent {
    poster: Poster,
    /// The bus BlueZ is on, to look the sender up.
    bluez: Connection,
    shared: Arc<Shared>,
}

async fn props(conn: &Connection, path: &str, iface: &str) -> zbus::Result<Props> {
    conn.call_method(Some(NAME), path, Some(PROPERTIES), "GetAll", &(iface,))
        .await?
        .body()
        .deserialize::<Props>()
}

async fn check_caller(conn: &Connection, hdr: &Header<'_>) -> Result<(), Error> {
    let owner = reprisebus::name_owner(conn, NAME).await;
    let sender = hdr.sender().map(|s| s.as_str());
    if reprisebus::sent_by(sender, owner.as_deref()) {
        return Ok(());
    }
    log::warn!("refusing an OBEX agent call from {sender:?}, which is not {NAME}");
    Err(Error::Rejected(format!("only {NAME} may call the agent")))
}

impl Agent {
    /// The sender's label and obexd's root folder; None when BlueZ doesn't list it as paired.
    async fn paired_sender(
        &self,
        conn: &Connection,
        session: &str,
    ) -> zbus::Result<Option<(String, PathBuf)>> {
        let s = props(conn, session, SESSION_IFACE).await?;
        let (Some(source), Some(dest), Some(root)) = (
            prop::<String>(&s, "Source"),
            prop::<String>(&s, "Destination"),
            prop::<String>(&s, "Root"),
        ) else {
            return Ok(None);
        };
        let objects = self
            .bluez
            .call_method(
                Some(super::bus::NAME),
                "/",
                Some(OBJECT_MANAGER),
                "GetManagedObjects",
                &(),
            )
            .await?
            .body()
            .deserialize::<Objects>()?;
        Ok(device_at(&objects, &source, &dest)
            .filter(|d| d.paired)
            .map(|d| (label(&d.alias, &d.address), PathBuf::from(root))))
    }

    /// False when the offer is dropped or [`ANSWER_WITHIN`] passes.
    async fn ask(&self, mut offer: Offer) -> bool {
        let (done, wait) = async_channel::bounded(1);
        offer.done = Some(done);
        let transfer = offer.transfer.clone();
        *lock(&self.shared.waiting) = Some(transfer.clone());
        self.poster.post(BzMsg::Offer(offer));
        let answer = match zruntime::SharedRuntime::current() {
            Ok(rt) => matches!(rt.timeout(ANSWER_WITHIN, wait.recv()).await, Ok(Ok(true))),
            Err(e) => {
                log::warn!("no timer to bound the offer with ({e}); refusing it");
                false
            }
        };
        {
            let mut waiting = lock(&self.shared.waiting);
            if waiting.as_ref() == Some(&transfer) {
                waiting.take();
            }
        }
        self.poster.post(BzMsg::OfferGone(transfer));
        answer
    }
}

#[zbus::interface(name = "org.bluez.obex.Agent1")]
impl Agent {
    async fn release(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<(), Error> {
        check_caller(conn, &hdr).await?;
        lock(&self.shared.registered).take();
        log::info!("obexd released the file transfer agent");
        Ok(())
    }

    /// The name obexd writes the file under in its root folder.
    async fn authorize_push(
        &self,
        transfer: OwnedObjectPath,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<String, Error> {
        check_caller(conn, &hdr).await?;
        let off = || Error::Rejected("receiving files is turned off".into());
        if !self.shared.receiving.load(Ordering::Relaxed) {
            return Err(off());
        }
        let Some(open) = lock(&self.shared.open).clone() else {
            return Err(Error::Rejected("Reprise is closing".into()));
        };
        let t = props(conn, transfer.as_str(), TRANSFER_IFACE).await?;
        let name = prop::<String>(&t, "Name").unwrap_or_default();
        let size = t.get("Size").and_then(|v| u64::try_from(v.clone()).ok());
        let session = t
            .get("Session")
            .and_then(|v| OwnedObjectPath::try_from(v.clone()).ok())
            .ok_or_else(|| Error::Rejected("the transfer names no session".into()))?;
        let Some((sender, root)) = self.paired_sender(conn, session.as_str()).await? else {
            log::warn!("refusing {name:?} from a device that is not paired");
            return Err(Error::Rejected("only paired devices may send files".into()));
        };
        let offer = Offer {
            transfer: transfer.to_string(),
            sender: sender.clone(),
            name: name.clone(),
            size,
            done: None,
        };
        if !self.ask(offer).await {
            return Err(Error::Rejected("declined".into()));
        }
        let reply = crate::receive::incoming_name(transfer.as_str());
        log::info!("receiving {name:?} from {sender}");
        let file = Accepted {
            incoming: root.join(&reply),
            name,
            sender,
            size,
            got: 0,
            _open: open,
        };
        {
            let mut accepted = lock(&self.shared.accepted);
            // Turned off while the box was up. Under this lock, as `unregister` looks: a file is
            // never under way without the agent that can stop it.
            if !self.shared.receiving.load(Ordering::Relaxed) {
                return Err(off());
            }
            accepted.insert(transfer.to_string(), file);
        }
        self.shared.tell(&self.poster);
        Ok(reply)
    }

    async fn cancel(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<(), Error> {
        check_caller(conn, &hdr).await?;
        self.shared.close_offer(&self.poster);
        Ok(())
    }
}

#[derive(Clone)]
pub struct Obex {
    conn: Connection,
    shared: Arc<Shared>,
}

/// A `RegisterAgent` may start obexd first, so it gets longer than a plain call.
pub(super) async fn session() -> zbus::Result<Connection> {
    let builder = zbus::connection::Builder::session().method_timeout(SET_TIMEOUT);
    builder.build().await
}

/// A task apart from BlueZ's, which an obexd that hangs then leaves alone. The sender closes once
/// [`Cmd::Quit`] is done.
pub(super) fn start(
    conn: impl Future<Output = zbus::Result<Connection>> + Send + 'static,
    bluez: Connection,
    poster: Poster,
) -> async_channel::Sender<Cmd> {
    let (tx, cmds) = async_channel::unbounded();
    zruntime::spawn(async move {
        let obex = match conn.await {
            Ok(c) => serve(c, bluez, poster.clone()).await,
            Err(e) => {
                log::info!("no session bus ({e}); files cannot be received");
                poster.post(BzMsg::Obex(false));
                None
            }
        };
        while let Ok(cmd) = cmds.recv().await {
            match (cmd, &obex) {
                (Cmd::Quit, None) => return,
                (Cmd::Quit, Some(o)) => return o.quit().await,
                (cmd, Some(o)) => o.command(cmd, &poster).await,
                (_, None) => {}
            }
        }
    })
    .detach();
    tx
}

async fn serve(conn: Connection, bluez: Connection, poster: Poster) -> Option<Obex> {
    let shared = Arc::new(Shared::new());
    let agent = Agent {
        poster: poster.clone(),
        bluez,
        shared: shared.clone(),
    };
    if let Err(e) = conn.object_server().at(PATH, agent).await {
        log::warn!("cannot serve the file transfer agent: {e}");
        poster.post(BzMsg::Obex(false));
        return None;
    }
    let obex = Obex { conn, shared };
    poster.post(BzMsg::Obex(present(&obex.conn, NAME).await));
    // Before the agent registers: a file accepted meanwhile would count as left behind.
    if let Some(cache) = reprisexdg::cache_home() {
        sweep(&obex.conn, &cache.join("obexd"), &poster).await;
    }
    obex.follow(poster).await;
    Some(obex)
}

/// Why obexd takes no files, in plain words.
fn refusal(e: &zbus::Error) -> String {
    match reprisebus::error::name(e) {
        Some(n) if n.ends_with(".AlreadyExists") => tr!("receive-other-program"),
        Some(_) => error_of(e),
        None => tr!("receive-no-answer"),
    }
}

/// Removes the files accepted transfers left in obexd's folder `root` when no transfer obexd
/// still lists writes them: a run that exited mid-transfer leaves its file there.
async fn sweep(conn: &Connection, root: &Path, poster: &Poster) {
    let mut live = HashSet::new();
    if reprisebus::name_owner(conn, NAME).await.is_some() {
        let list = Some(OBJECT_MANAGER);
        let asked = conn.call_method(Some(NAME), "/", list, "GetManagedObjects", &());
        let objects = reprisebus::within(reprisebus::METHOD_TIMEOUT, asked)
            .await
            .and_then(|m| m.body().deserialize::<Objects>());
        match objects {
            Ok(o) => live.extend(
                (o.iter())
                    .filter(|(_, ifaces)| ifaces.contains_key(TRANSFER_IFACE))
                    .map(|(p, _)| crate::receive::incoming_name(p.as_str())),
            ),
            Err(e) => {
                log::info!("cannot list obexd's transfers ({e}); its folder stays as it is");
                return;
            }
        }
    }
    let root = root.to_path_buf();
    let (done, swept) = async_channel::bounded(1);
    let job = move || {
        let _ = done.send_blocking(remove_left(&root, &live));
    };
    let thread = std::thread::Builder::new().name("obex-sweep".into());
    if let Err(e) = thread.spawn(job) {
        log::warn!("cannot look for unfinished files: {e}");
    }
    if let Ok(removed @ 1..) = swept.recv().await {
        poster.post(BzMsg::LeftBehind(removed));
    }
}

/// How many went. Blocks as long as the home folder takes to answer.
fn remove_left(root: &Path, live: &HashSet<String>) -> usize {
    let mut removed = 0;
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let left = name.starts_with(crate::receive::INCOMING) && !live.contains(name);
        if left && e.file_type().is_ok_and(|t| t.is_file()) {
            match std::fs::remove_file(e.path()) {
                Ok(()) => {
                    log::info!("removed {name}, left by an unfinished transfer");
                    removed += 1;
                }
                Err(err) => log::warn!("cannot remove {}: {err}", e.path().display()),
            }
        }
    }
    removed
}

impl Obex {
    async fn command(&self, cmd: Cmd, poster: &Poster) {
        let failed = match &cmd {
            Cmd::Receive { on, asked } => {
                if !on {
                    self.shared.close_offer(poster);
                }
                let refused = self.receive(*on).await.err().map(|e| refusal(&e));
                poster.post(BzMsg::ReceiveRefused(refused.clone()));
                refused.filter(|_| *asked)
            }
            Cmd::StopReceiving(transfer) => {
                let r = self.stop(transfer).await;
                r.err().map(|e| refusal(&e))
            }
            _ => {
                poster.post(BzMsg::Obex(present(&self.conn, NAME).await));
                None
            }
        };
        if let Some(body) = failed {
            poster.post(BzMsg::Failed { cmd, body });
        }
    }

    async fn agent_manager(&self, method: &str) -> zbus::Result<()> {
        let agent = (ObjectPath::from_static_str_unchecked(PATH),);
        let (path, iface) = (MANAGER_PATH, Some(MANAGER_IFACE));
        let call = (self.conn).call_method(Some(NAME), path, iface, method, &agent);
        call.await.map(|_| ())
    }

    async fn stop(&self, transfer: &str) -> zbus::Result<()> {
        let iface = Some(TRANSFER_IFACE);
        let call = (self.conn).call_method(Some(NAME), transfer, iface, "Cancel", &());
        call.await.map(|_| ())
    }

    /// The sender hears that a file under way did not arrive; one already complete still moves into
    /// Downloads. Returns with no file left under way, however long obexd takes.
    async fn quit(&self) {
        self.shared.receiving.store(false, Ordering::Relaxed);
        lock(&self.shared.open).take();
        let under_way: Vec<String> = lock(&self.shared.accepted).keys().cloned().collect();
        for t in under_way {
            if let Err(e) = self.stop(&t).await {
                log::info!("could not stop {t}: {e}");
            }
        }
        let _ = self.shared.ended.recv().await;
    }

    async fn receive(&self, on: bool) -> zbus::Result<()> {
        self.shared.receiving.store(on, Ordering::Relaxed);
        if on {
            if lock(&self.shared.registered).is_some() {
                return Ok(());
            }
            return self.register().await;
        }
        self.unregister().await;
        Ok(())
    }

    /// Waits for the last file under way: obexd stops a transfer only for the connection its agent
    /// is registered on.
    async fn unregister(&self) {
        let off = !self.shared.receiving.load(Ordering::Relaxed);
        if off
            && lock(&self.shared.accepted).is_empty()
            && lock(&self.shared.registered).take().is_some()
            && let Err(e) = self.agent_manager("UnregisterAgent").await
        {
            log::info!("obexd did not drop the file transfer agent ({e})");
        }
    }

    async fn register(&self) -> zbus::Result<()> {
        self.shared.registering.store(true, Ordering::Relaxed);
        let r = self.agent_manager("RegisterAgent").await;
        match &r {
            Ok(()) => {
                *lock(&self.shared.registered) = reprisebus::name_owner(&self.conn, NAME).await;
                log::info!("registered as the file transfer agent");
            }
            Err(e) => log::info!("obexd did not take the file transfer agent ({e})"),
        }
        self.shared.registering.store(false, Ordering::Relaxed);
        r
    }

    /// A restarted obexd forgets the transfers and the agent. A transfer that never started is
    /// removed with no status of its own.
    async fn follow(&self, poster: Poster) {
        let status = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NAME)
            .interface(PROPERTIES)
            .member("PropertiesChanged")
            .add_arg(TRANSFER_IFACE)
            .build();
        let removed = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NAME)
            .interface(OBJECT_MANAGER)
            .member("InterfacesRemoved")
            .build();
        let mut rules = Vec::new();
        for rule in [status, removed] {
            match rule {
                Ok(r) => rules.push(r.into()),
                Err(e) => log::warn!("no match rule for transfers: {e}"),
            }
        }
        let mut signals = reprisebus::signals(&self.conn, NAME, rules).await;
        let me = self.clone();
        zruntime::spawn(async move {
            while let Some(s) = signals.next().await {
                match s {
                    reprisebus::Signal::Message(m) => {
                        me.changed(&m, &poster);
                        me.unregister().await;
                    }
                    reprisebus::Signal::OwnerChanged => me.restarted(&poster).await,
                }
            }
        })
        .detach();
    }

    fn changed(&self, m: &zbus::Message, poster: &Poster) {
        let hdr = m.header();
        if hdr.member().is_some_and(|n| n == "InterfacesRemoved") {
            let Ok((path, ifaces)) = m.body().deserialize::<(OwnedObjectPath, Vec<String>)>()
            else {
                return;
            };
            let gone = ifaces.iter().any(|i| i == TRANSFER_IFACE);
            if gone && let Some(a) = self.shared.take(path.as_str(), poster) {
                finish(a, false, poster);
            }
            return;
        }
        let Some(path) = hdr.path().map(|p| p.to_string()) else {
            return;
        };
        let Ok((_, changed, _)) = m
            .body()
            .deserialize::<(String, HashMap<String, OwnedVariant>, Vec<String>)>()
        else {
            return;
        };
        if let Some(got) = prop::<u64>(&changed, "Transferred") {
            self.moved_on(&path, got, poster);
        }
        let status = prop::<String>(&changed, "Status");
        let Some(done) = status
            .as_deref()
            .filter(|s| matches!(*s, "complete" | "error"))
        else {
            return;
        };
        let Some(a) = self.shared.take(&path, poster) else {
            return;
        };
        finish(a, done == "complete", poster);
    }

    fn moved_on(&self, transfer: &str, got: u64, poster: &Poster) {
        match lock(&self.shared.accepted).get_mut(transfer) {
            Some(a) => a.got = got,
            None => return,
        }
        let now = Instant::now();
        let mut told = lock(&self.shared.told);
        if told.is_none_or(|t| now.duration_since(t) >= TELL_EVERY) {
            *told = Some(now);
            self.shared.tell(poster);
        }
    }

    async fn restarted(&self, poster: &Poster) {
        let lost = std::mem::take(&mut *lock(&self.shared.accepted));
        if !lost.is_empty() {
            self.shared.tell(poster);
        }
        // A fresh obexd counts its transfers from 0 again, so a new file may take a lost one's name.
        for a in lost.into_values() {
            let _ = finish(a, false, poster).recv().await;
        }
        // An obexd that went away is started again, so the computer keeps offering Object Push.
        let owner = reprisebus::name_owner(&self.conn, NAME).await;
        let fresh = (owner.is_none() || *lock(&self.shared.registered) != owner)
            && !self.shared.registering.load(Ordering::Relaxed);
        if !fresh {
            return;
        }
        lock(&self.shared.registered).take();
        if self.shared.receiving.load(Ordering::Relaxed) {
            let refused = self.register().await.err().map(|e| refusal(&e));
            poster.post(BzMsg::ReceiveRefused(refused));
        }
    }
}

/// On a thread of its own: the home folder may take long to answer, and the move into Downloads may
/// copy the whole file. The receiver closes once the file is moved or gone.
fn finish(a: Accepted, complete: bool, poster: &Poster) -> async_channel::Receiver<()> {
    let poster = poster.clone();
    let (open, ended) = async_channel::bounded(1);
    let end = move || {
        let _open = open;
        if complete {
            return land(a, &poster);
        }
        log::warn!(
            "{:?} from {} stopped before it was complete",
            a.name,
            a.sender
        );
        not_received(a, &poster);
    };
    let thread = std::thread::Builder::new().name("obex-land".into());
    if let Err(e) = thread.spawn(end) {
        log::warn!("cannot start moving a received file: {e}");
    }
    ended
}

fn land(a: Accepted, poster: &Poster) {
    let landed = match crate::receive::downloads() {
        Some(dir) => crate::receive::land(&a.incoming, &dir, &a.name),
        None => Err(std::io::Error::other("no home folder")),
    };
    match landed {
        Ok(path) => {
            log::info!("received {}", path.display());
            poster.post(BzMsg::Received {
                path,
                sender: a.sender,
            });
        }
        Err(e) => {
            log::warn!("cannot move {} into Downloads: {e}", a.incoming.display());
            not_received(a, poster);
        }
    }
}

fn not_received(a: Accepted, poster: &Poster) {
    let _ = std::fs::remove_file(&a.incoming);
    poster.post(BzMsg::NotReceived {
        name: a.name,
        sender: a.sender,
    });
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::sync::mpsc;

    pub(crate) use reprisebus::testbus::{Bus, bus};

    pub(crate) use reprisebus::testbus::connect;

    const ADAPTER: &str = "00:AA:01:00:00:00";
    const PAIRED: &str = "AA:BB:CC:DD:EE:01";
    const STRANGER: &str = "AA:BB:CC:DD:EE:02";
    const SESSION: &str = "/org/bluez/obex/server/session0";
    /// An offer is posted before the agent replies, so one missing past the reply never came.
    const SHORT: Duration = Duration::from_millis(300);
    const LONG: Duration = reprisebus::testbus::CEILING;
    const TRANSFER: &str = "/org/bluez/obex/server/session0/transfer0";

    struct FakeAdapter;

    #[zbus::interface(name = "org.bluez.Adapter1")]
    impl FakeAdapter {
        #[zbus(property)]
        fn address(&self) -> String {
            ADAPTER.into()
        }
    }

    struct FakeDevice {
        address: &'static str,
        paired: bool,
    }

    #[zbus::interface(name = "org.bluez.Device1")]
    impl FakeDevice {
        #[zbus(property)]
        fn address(&self) -> String {
            self.address.into()
        }
        #[zbus(property)]
        fn alias(&self) -> String {
            "Pixel".into()
        }
        #[zbus(property)]
        fn paired(&self) -> bool {
            self.paired
        }
    }

    struct FakeSession {
        destination: &'static str,
        root: String,
    }

    #[zbus::interface(name = "org.bluez.obex.Session1")]
    impl FakeSession {
        #[zbus(property)]
        fn source(&self) -> String {
            ADAPTER.into()
        }
        #[zbus(property)]
        fn destination(&self) -> String {
            self.destination.into()
        }
        #[zbus(property)]
        fn root(&self) -> String {
            self.root.clone()
        }
    }

    fn root_for(name: &str) -> PathBuf {
        let home = crate::receive::downloads().unwrap();
        home.parent()
            .unwrap()
            .join(".cache")
            .join(format!("obexd-{}", crate::receive::safe_name(name)))
    }

    struct FakeTransfer {
        name: String,
        status: String,
        got: u64,
        agent: Arc<AtomicBool>,
    }

    #[zbus::interface(name = "org.bluez.obex.Transfer1")]
    impl FakeTransfer {
        #[zbus(property)]
        fn name(&self) -> String {
            self.name.clone()
        }
        #[zbus(property)]
        fn size(&self) -> u64 {
            1234
        }
        #[zbus(property)]
        fn session(&self) -> OwnedObjectPath {
            OwnedObjectPath::try_from(SESSION).unwrap()
        }
        #[zbus(property)]
        fn status(&self) -> String {
            self.status.clone()
        }
        #[zbus(property)]
        fn transferred(&self) -> u64 {
            self.got
        }
        async fn cancel(
            &mut self,
            #[zbus(signal_emitter)] on: zbus::object_server::SignalEmitter<'_>,
        ) -> zbus::fdo::Result<()> {
            if !self.agent.load(Ordering::SeqCst) {
                return Err(zbus::fdo::Error::Failed("Agent does not exist".into()));
            }
            self.status = "error".into();
            self.status_changed(&on).await.unwrap();
            Ok(())
        }
    }

    /// Says each registration, and holds whether there is an agent now.
    struct FakeManager(mpsc::Sender<String>, Arc<AtomicBool>);

    #[zbus::interface(name = "org.bluez.obex.AgentManager1")]
    impl FakeManager {
        fn register_agent(&self, agent: OwnedObjectPath) {
            self.1.store(true, Ordering::SeqCst);
            let _ = self.0.send(agent.to_string());
        }
        fn unregister_agent(&self, _agent: OwnedObjectPath) {
            self.1.store(false, Ordering::SeqCst);
        }
    }

    /// One paired and one unpaired device, and an obexd whose transfer of `name` comes from `from`.
    async fn fakes(
        address: &str,
        name: &str,
        from: &'static str,
    ) -> (Connection, Connection, mpsc::Receiver<String>) {
        let bluez = connect(address).await;
        reprisebus::testbus::serve(&bluez, "/", zbus::fdo::ObjectManager).await;
        reprisebus::testbus::serve(&bluez, "/org/bluez/hci0", FakeAdapter).await;
        for (address, paired) in [(PAIRED, true), (STRANGER, false)] {
            let path = format!("/org/bluez/hci0/dev_{}", address.replace(':', "_"));
            reprisebus::testbus::serve(&bluez, path, FakeDevice { address, paired }).await;
        }
        bluez.request_name(super::super::bus::NAME).await.unwrap();
        let obexd = connect(address).await;
        let (tx, registered) = mpsc::channel();
        reprisebus::testbus::serve(&obexd, "/", zbus::fdo::ObjectManager).await;
        let agent = Arc::<AtomicBool>::default();
        let manager = FakeManager(tx, agent.clone());
        reprisebus::testbus::serve(&obexd, MANAGER_PATH, manager).await;
        let root = root_for(name);
        std::fs::create_dir_all(&root).unwrap();
        let session = FakeSession {
            destination: from,
            root: root.to_string_lossy().into_owned(),
        };
        reprisebus::testbus::serve(&obexd, SESSION, session).await;
        let transfer = FakeTransfer {
            name: name.into(),
            status: "queued".into(),
            got: 0,
            agent,
        };
        reprisebus::testbus::serve(&obexd, TRANSFER, transfer).await;
        obexd.request_name(NAME).await.unwrap();
        (bluez, obexd, registered)
    }

    /// Answers every offer `accept`, and hands on what the agent posts.
    fn user(rx: mpsc::Receiver<BzMsg>, accept: bool) -> mpsc::Receiver<BzMsg> {
        let (tx, out) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(mut m) = rx.recv() {
                if let BzMsg::Offer(o) = &mut m {
                    o.answer(accept);
                }
                if tx.send(m).is_err() {
                    return;
                }
            }
        });
        out
    }

    fn next(
        rx: &mpsc::Receiver<BzMsg>,
        wait: Duration,
        what: impl Fn(&BzMsg) -> bool,
    ) -> Option<BzMsg> {
        let until = std::time::Instant::now() + wait;
        while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(m) if what(&m) => return Some(m),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    }

    async fn push(obexd: &Connection, agent: &Connection) -> zbus::Result<String> {
        push_at(obexd, agent, TRANSFER).await
    }

    async fn push_at(obexd: &Connection, agent: &Connection, t: &str) -> zbus::Result<String> {
        let path = ObjectPath::try_from(t).unwrap();
        obexd
            .call_method(
                agent.unique_name().map(|n| n.as_str()),
                PATH,
                Some("org.bluez.obex.Agent1"),
                "AuthorizePush",
                &(&path,),
            )
            .await?
            .body()
            .deserialize::<String>()
    }

    fn rejected(r: zbus::Result<String>) -> bool {
        reprisebus::error::name(&r.unwrap_err()).as_deref() == Some("org.bluez.obex.Error.Rejected")
    }

    /// The bus comes back too: the agent still reads signals after `body` returns.
    fn with_agent<T>(
        name: &str,
        from: &'static str,
        accept: bool,
        body: impl AsyncFnOnce(&str, &Connection, &Connection, &Obex) -> T,
    ) -> Option<(T, mpsc::Receiver<BzMsg>, mpsc::Receiver<String>, Bus)> {
        let bus = bus()?;
        let (poster, rx) = Poster::channel(repriseapp::Waker::noop());
        let posted = user(rx, accept);
        let (out, posted, registered) = zbus::block_on(async {
            let (_bluez, obexd, registered) = fakes(&bus.1, name, from).await;
            let conn = connect(&bus.1).await;
            let obex = serve(conn.clone(), conn.clone(), poster)
                .await
                .expect("served");
            obex.receive(true).await.unwrap();
            let out = body(&bus.1, &obexd, &conn, &obex).await;
            (out, posted, registered)
        });
        Some((out, posted, registered, bus))
    }

    /// obexd writing `reply` into its root folder for a transfer of `name`, then ending it
    /// `complete` (a Status change) or not (the transfer object goes without one).
    async fn obexd_ends(obexd: &Connection, name: &str, reply: &str, complete: bool) {
        std::fs::write(root_for(name).join(reply), "picture").unwrap();
        let server = obexd.object_server();
        if !complete {
            server.remove::<FakeTransfer, _>(TRANSFER).await.unwrap();
            return;
        }
        let iface = server.interface::<_, FakeTransfer>(TRANSFER).await.unwrap();
        iface.get_mut().await.status = "complete".into();
        iface
            .get()
            .await
            .status_changed(iface.signal_emitter())
            .await
            .unwrap();
    }

    #[test]
    fn an_accepted_file_from_a_paired_device_moves_to_downloads_once_complete() {
        let name = ".holiday photo.jpg";
        let got = with_agent(name, PAIRED, true, async |_, obexd, conn, _| {
            let reply = push(obexd, conn).await.expect("accepted");
            obexd_ends(obexd, name, &reply, true).await;
            reply
        });
        let Some((reply, posted, registered, _bus)) = got else {
            return;
        };
        assert_eq!(registered.try_recv().as_deref(), Ok(PATH));
        assert_eq!(
            reply, ".reprise-session0-transfer0",
            "a bare name: obexd's root folder"
        );
        assert!(matches!(
            next(&posted, LONG, |m| matches!(m, BzMsg::Obex(_))),
            Some(BzMsg::Obex(true))
        ));
        let offer = next(&posted, LONG, |m| matches!(m, BzMsg::Offer(_)));
        assert!(
            matches!(&offer, Some(BzMsg::Offer(o)) if o.sender == "Pixel (AA:BB:CC:DD:EE:01)" && o.size == Some(1234)),
            "{offer:?}"
        );
        let want = crate::receive::downloads()
            .unwrap()
            .join("holiday photo.jpg");
        let done = next(&posted, LONG, |m| matches!(m, BzMsg::Received { .. }));
        assert!(
            matches!(&done, Some(BzMsg::Received { path, .. }) if *path == want),
            "{done:?}"
        );
        assert_eq!(std::fs::read_to_string(&want).unwrap(), "picture");
        assert!(!root_for(name).join(&reply).exists(), "moved, not copied");
    }

    #[test]
    fn a_transfer_gone_without_completing_is_not_received_and_its_file_goes() {
        let name = "cut short.jpg";
        let got = with_agent(name, PAIRED, true, async |_, obexd, conn, _| {
            let reply = push(obexd, conn).await.expect("accepted");
            obexd_ends(obexd, name, &reply, false).await;
            reply
        });
        let Some((reply, posted, _, _bus)) = got else {
            return;
        };
        let done = next(&posted, LONG, |m| matches!(m, BzMsg::NotReceived { .. }));
        assert!(
            matches!(&done, Some(BzMsg::NotReceived { name: n, .. }) if n == name),
            "{done:?}"
        );
        assert!(!root_for(name).join(&reply).exists());
        assert!(!crate::receive::downloads().unwrap().join(name).exists());
    }

    #[test]
    fn a_stop_or_an_exit_ends_the_transfer_and_a_complete_file_still_lands() {
        let stop = || Cmd::StopReceiving(TRANSFER.into());
        // `off` unticks Receive files while the file is under way.
        for (name, off, cmd, complete) in [
            ("stopped.mp4", false, stop(), false),
            ("unticked.mp4", true, stop(), false),
            ("left.mp4", true, Cmd::Quit, false),
            ("done.mp4", false, Cmd::Quit, true),
        ] {
            let Some(bus) = bus() else {
                return;
            };
            let (poster, rx) = Poster::channel(repriseapp::Waker::noop());
            let posted = user(rx, true);
            let quits = cmd == Cmd::Quit;
            let (reply, agent, _keep) = zbus::block_on(async {
                let (bluez, obexd, registered) = fakes(&bus.1, name, PAIRED).await;
                let conn = connect(&bus.1).await;
                let ours = conn.clone();
                let cmds = start(async { Ok(ours) }, conn.clone(), poster);
                let receive = |on| Cmd::Receive { on, asked: true };
                cmds.send(receive(true)).await.unwrap();
                let rt = zruntime::SharedRuntime::current().unwrap();
                let called = rt.timeout(LONG, async {
                    while registered.try_recv().is_err() {
                        rt.sleep(Duration::from_millis(5)).await;
                    }
                });
                called.await.expect("the agent registers");
                let reply = push(&obexd, &conn).await.expect("accepted");
                std::fs::write(root_for(name).join(&reply), "pic").unwrap();
                let server = obexd.object_server();
                let transfer = server.interface::<_, FakeTransfer>(TRANSFER).await.unwrap();
                transfer.get_mut().await.got = 617;
                let on = transfer.signal_emitter();
                transfer.get().await.transferred_changed(on).await.unwrap();
                let agent = transfer.get().await.agent.clone();
                if complete {
                    obexd_ends(&obexd, name, &reply, true).await;
                }
                if off {
                    cmds.send(receive(false)).await.unwrap();
                }
                cmds.send(cmd).await.unwrap();
                if quits {
                    let closed = rt.timeout(LONG, cmds.closed());
                    closed.await.expect("nothing is under way");
                }
                (reply, agent, (bluez, obexd, cmds))
            });
            let landed = crate::receive::downloads().unwrap().join(name);
            if !quits {
                let end = |m: &BzMsg| matches!(m, BzMsg::NotReceived { .. });
                assert!(next(&posted, LONG, end).is_some(), "{name}");
            }
            if off && !quits {
                let gone = || !agent.load(Ordering::SeqCst);
                reprisebus::testbus::until("the agent goes with the last file", gone);
            }
            assert!(!root_for(name).join(&reply).exists(), "{name}");
            assert_eq!(landed.exists(), complete, "{name}");
            if quits {
                let told = |m: &BzMsg| matches!(m, BzMsg::Receiving(_));
                let mut lists: Vec<Vec<Option<u64>>> = Vec::new();
                while lists.last().is_none_or(|l| !l.is_empty()) {
                    match next(&posted, LONG, told) {
                        Some(BzMsg::Receiving(l)) => {
                            lists.push(l.iter().map(Transfer::percent).collect());
                        }
                        other => panic!("{lists:?}, then {other:?}"),
                    }
                }
                assert_eq!(lists, [vec![Some(0)], vec![Some(50)], vec![]], "{name}");
            }
        }
    }

    #[test]
    fn an_obexd_with_another_agent_is_told_on_the_sheet_and_in_a_box_only_when_asked() {
        #[derive(zbus::DBusError, Debug)]
        #[zbus(prefix = "org.bluez.obex.Error")]
        enum Refusal {
            AlreadyExists(String),
        }
        struct Taken;
        #[zbus::interface(name = "org.bluez.obex.AgentManager1")]
        impl Taken {
            fn register_agent(&self, _agent: OwnedObjectPath) -> Result<(), Refusal> {
                Err(Refusal::AlreadyExists("Already Exists".into()))
            }
        }
        let Some(bus) = bus() else {
            return;
        };
        let (poster, rx) = Poster::channel(repriseapp::Waker::noop());
        zbus::block_on(async {
            let obexd = connect(&bus.1).await;
            reprisebus::testbus::serve(&obexd, MANAGER_PATH, Taken).await;
            obexd.request_name(NAME).await.unwrap();
            let conn = connect(&bus.1).await;
            let bluez = conn.clone();
            let cmds = start(async { Ok(conn) }, bluez, poster);
            for asked in [false, true] {
                let on = Cmd::Receive { on: true, asked };
                cmds.send(on).await.unwrap();
            }
            cmds.send(Cmd::Quit).await.unwrap();
            cmds.closed().await;
        });
        let why = "Another program already receives files over Bluetooth.";
        let told: Vec<String> = (rx.try_iter())
            .filter_map(|m| match m {
                BzMsg::ReceiveRefused(why) => Some(format!("note: {}", why.unwrap_or_default())),
                BzMsg::Failed { body, .. } => Some(format!("box: {body}")),
                _ => None,
            })
            .collect();
        let (note, shown) = (format!("note: {why}"), format!("box: {why}"));
        assert_eq!(told, [note.clone(), note, shown]);
    }

    #[test]
    fn an_unpaired_device_is_refused_without_asking() {
        let got = with_agent("stranger.txt", STRANGER, true, async |_, obexd, conn, _| {
            push(obexd, conn).await
        });
        let Some((reply, posted, _, _bus)) = got else {
            return;
        };
        assert!(rejected(reply));
        assert!(next(&posted, SHORT, |m| matches!(m, BzMsg::Offer(_))).is_none());
    }

    #[test]
    fn a_declined_file_is_refused() {
        let got = with_agent("declined.txt", PAIRED, false, async |_, obexd, conn, _| {
            push(obexd, conn).await
        });
        let Some((reply, _, _, _bus)) = got else {
            return;
        };
        assert!(rejected(reply));
    }

    #[test]
    fn only_obexd_may_ask_and_only_while_receiving() {
        let got = with_agent(
            "other.txt",
            PAIRED,
            true,
            async |address, obexd, conn, obex| {
                let other = connect(address).await;
                let stranger = push(&other, conn).await;
                obex.receive(false).await.unwrap();
                let off = push(obexd, conn).await;
                (stranger, off)
            },
        );
        let Some(((stranger, off), posted, _, _bus)) = got else {
            return;
        };
        assert!(rejected(stranger), "not the owner of {NAME}");
        assert!(rejected(off), "receiving turned off");
        assert!(next(&posted, SHORT, |m| matches!(m, BzMsg::Offer(_))).is_none());
    }

    #[test]
    fn turning_receiving_off_closes_the_open_offer_and_a_late_yes_is_refused() {
        let Some(bus) = bus() else {
            return;
        };
        let (poster, rx) = Poster::channel(repriseapp::Waker::noop());
        let (obexd, conn, obex, _bluez) = zbus::block_on(async {
            let (bluez, obexd, _) = fakes(&bus.1, "late.txt", PAIRED).await;
            let conn = connect(&bus.1).await;
            let served = serve(conn.clone(), conn.clone(), poster.clone()).await;
            let obex = served.expect("served");
            obex.receive(true).await.unwrap();
            (obexd, conn, obex, bluez)
        });
        let answer = std::thread::spawn(move || zbus::block_on(push(&obexd, &conn)));
        let offer = next(&rx, LONG, |m| matches!(m, BzMsg::Offer(_)));
        let Some(BzMsg::Offer(mut offer)) = offer else {
            panic!("{offer:?}");
        };
        let off = Cmd::Receive {
            on: false,
            asked: true,
        };
        zbus::block_on(obex.command(off, &poster));
        assert!(next(&rx, LONG, |m| matches!(m, BzMsg::OfferGone(_))).is_some());
        offer.answer(true);
        assert!(rejected(answer.join().unwrap()));
    }

    #[test]
    fn an_agent_not_receiving_never_registers_even_when_obexd_restarts() {
        let Some(bus) = bus() else {
            return;
        };
        let (poster, _rx) = Poster::channel(repriseapp::Waker::noop());
        let (first, second, obex, _conns) = zbus::block_on(async {
            let (bluez, obexd, first) = fakes(&bus.1, "idle.txt", PAIRED).await;
            let conn = connect(&bus.1).await;
            let obex = serve(conn.clone(), conn.clone(), poster)
                .await
                .expect("served");
            // Unticked with a file under way, which kept the agent.
            *lock(&obex.shared.registered) = obexd.unique_name().map(|n| n.to_string());
            obexd.release_name(NAME).await.unwrap();
            let again = connect(&bus.1).await;
            let (tx, second) = mpsc::channel();
            reprisebus::testbus::serve(&again, MANAGER_PATH, FakeManager(tx, Arc::default())).await;
            again.request_name(NAME).await.unwrap();
            (first, second, obex, (bluez, obexd, again))
        });
        assert!(
            first.recv_timeout(SHORT).is_err(),
            "not registered at start"
        );
        assert!(
            second.recv_timeout(SHORT).is_err(),
            "not registered on restart"
        );
        zbus::block_on(obex.receive(true)).unwrap();
        assert_eq!(second.recv_timeout(LONG).as_deref(), Ok(PATH));
    }

    async fn obexd_cancels(obexd: &Connection, agent: &Connection) {
        let name = agent.unique_name().map(|n| n.as_str());
        let agent1 = Some("org.bluez.obex.Agent1");
        (obexd.call_method(name, PATH, agent1, "Cancel", &()).await).expect("cancelled");
    }

    #[test]
    fn a_cancel_after_the_first_prompt_closes_ends_the_second_offer() {
        const SECOND: &str = "/org/bluez/obex/server/session0/transfer1";
        let Some(bus) = bus() else {
            return;
        };
        let (poster, rx) = Poster::channel(repriseapp::Waker::noop());
        let (obexd, conn, _keep) = zbus::block_on(async {
            let (bluez, obexd, _) = fakes(&bus.1, "first.txt", PAIRED).await;
            let second = FakeTransfer {
                name: "second.txt".into(),
                status: "queued".into(),
                got: 0,
                agent: Arc::default(),
            };
            reprisebus::testbus::serve(&obexd, SECOND, second).await;
            let conn = connect(&bus.1).await;
            let obex = serve(conn.clone(), conn.clone(), poster)
                .await
                .expect("served");
            obex.receive(true).await.unwrap();
            (obexd, conn, (bluez, obex))
        });
        let offer = |want: &str| match next(&rx, LONG, |m| matches!(m, BzMsg::Offer(_))) {
            Some(BzMsg::Offer(o)) if o.transfer == want => o,
            other => panic!("{other:?}"),
        };
        let gone = |want: &str| {
            next(&rx, LONG, |m| matches!(m, BzMsg::OfferGone(t) if t == want)).is_some()
        };
        let pushing = |t: &'static str| {
            let (obexd, conn) = (obexd.clone(), conn.clone());
            std::thread::spawn(move || zbus::block_on(push_at(&obexd, &conn, t)))
        };
        let first = pushing(TRANSFER);
        let first_offer = offer(TRANSFER);
        zbus::block_on(obexd_cancels(&obexd, &conn));
        assert!(gone(TRANSFER));
        let second = pushing(SECOND);
        let second_offer = offer(SECOND);
        drop(first_offer);
        assert!(rejected(first.join().unwrap()));
        assert!(gone(TRANSFER), "the first prompt closes");
        zbus::block_on(obexd_cancels(&obexd, &conn));
        assert!(
            gone(SECOND),
            "obexd's next Cancel is about the second offer"
        );
        drop(second_offer);
        assert!(rejected(second.join().unwrap()));
    }

    #[test]
    fn files_left_by_unfinished_transfers_go_and_live_ones_stay() {
        let Some(bus) = bus() else {
            return;
        };
        let root = root_for("left over.txt");
        std::fs::create_dir_all(&root).unwrap();
        let live = crate::receive::incoming_name(TRANSFER);
        let names = [live.as_str(), ".reprise-session3-transfer9", "photo.jpg"];
        for n in names {
            std::fs::write(root.join(n), "part").unwrap();
        }
        let listed = || {
            let mut names: Vec<String> = std::fs::read_dir(&root)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        let (poster, posted) = Poster::channel(repriseapp::Waker::noop());
        let left = || matches!(posted.try_recv(), Ok(BzMsg::LeftBehind(1)));
        zbus::block_on(async {
            let conn = connect(&bus.1).await;
            let (_bluez, obexd, _) = fakes(&bus.1, "left over.txt", PAIRED).await;
            sweep(&conn, &root, &poster).await;
            assert_eq!(
                listed(),
                [live.as_str(), "photo.jpg"],
                "the transfer obexd lists stays"
            );
            assert!(left(), "the other is told");
            obexd.release_name(NAME).await.unwrap();
            sweep(&conn, &root, &poster).await;
            assert_eq!(listed(), ["photo.jpg"], "with obexd gone nothing writes it");
            assert!(left());
            sweep(&conn, &root, &poster).await;
            assert!(posted.try_recv().is_err(), "nothing was left");
        });
    }
}
