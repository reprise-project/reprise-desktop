//! reprise-portal: xdg-desktop-portal backend (ScreenCast, Screenshot, RemoteDesktop, Clipboard, InputCapture, GlobalShortcuts, Access,
//! FileChooser, AppChooser, Notification, Inhibit, Background, Wallpaper, Email, Account, DynamicLauncher, Usb) as `org.freedesktop.impl.portal.desktop.reprise`; dialogs run in a child process (`dialog`).
//! It serves only while Reprise is the session's compositor (see `owner`).

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("portal");

mod access;
mod account;
mod appchoose;
mod appchooser;
mod background;
mod cast;
mod choices;
mod clipboard;
mod dialog;
mod dynamiclauncher;
mod email;
mod filechooser;
mod filepick;
mod filters;
mod globalshortcuts;
mod grants;
mod inhibit;
mod inputcapture;
mod inputlink;
mod inputproto;
mod lastpick;
mod lockmode;
mod notification;
mod owner;
mod permit;
mod picker;
mod remotedesktop;
mod remotenotice;
mod savedpdf;
mod screenshot;
mod shares;
#[cfg(test)]
mod sharetests;
mod shortcutconf;
mod stills;
mod stops;
mod trusted;
mod usb;
mod wallpaper;
mod wayland;

use cast::Cast;
use reprisebus::asker::Asker;
use reprisebus::mutex::lock;
use reprisebus::tray::AppWindow;
use reprisekit::controls::askingapp::AskingApp;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wayland::{Target, Wayland};
use zbus::object_server::SignalEmitter;
use zbus::{
    DeserializeDict, ObjectPath, OwnedObjectPath, OwnedVariant, SerializeDict, Type, Variant,
};

const BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.reprise";
/// xdg-desktop-portal: the one peer that may call this backend.
const FRONTEND: &str = "org.freedesktop.portal.Desktop";
pub(crate) const PATH: &str = "/org/freedesktop/portal/desktop";
const SESSION_PREFIX: &str = "/org/freedesktop/portal/desktop/session/";
const REQUEST_PREFIX: &str = "/org/freedesktop/portal/desktop/request/";

const RESPONSE_OK: u32 = 0;
const RESPONSE_CANCELLED: u32 = 1;
const RESPONSE_OTHER: u32 = 2;

const SOURCE_MONITOR: u32 = 1;
const SOURCE_WINDOW: u32 = 2;
const SOURCE_VIRTUAL: u32 = 4;
const CURSOR_HIDDEN: u32 = 1;
const CURSOR_EMBEDDED: u32 = 2;
const CURSOR_METADATA: u32 = 4;

/// The vendor tag in `restore_data`: ("reprise", 4, "<app id>:<grant>"),
/// the grant being "kept:<id>:<what>" for one the user ticked Remember on, its id in
/// [`grants::Grants`] and what it allows "output:<name>", "toplevel:<identifier>" or
/// "remote-desktop:<devices and clipboard bits>[;<output or toplevel>]", or "allowed:<id>" for a
/// share allowed without it ([`shares::Shares`]). A token restores only for the app it was issued
/// to; tokens of earlier versions restore nothing.
const RESTORE_VENDOR: &str = "reprise";
const RESTORE_VERSION: u32 = 4;
const KEPT: &str = "kept:";
const ALLOWED: &str = "allowed:";

/// The app id of this program's dialogs, which the picker never lists.
const APP_ID: &str = "reprise.portal";

pub(crate) type Results = HashMap<String, OwnedVariant>;

pub(crate) fn text(o: &HashMap<String, Variant<'_>>, key: &str) -> Option<String> {
    match o.get(key) {
        Some(Variant::Str(s)) => Some(s.to_string()),
        _ => None,
    }
}

pub(crate) fn flag(o: &HashMap<String, Variant<'_>>, key: &str) -> Option<bool> {
    match o.get(key) {
        Some(Variant::Bool(b)) => Some(*b),
        _ => None,
    }
}

/// `v` must hold no file descriptor.
pub(crate) fn owned<'a>(v: impl Into<Variant<'a>>) -> OwnedVariant {
    v.into().try_to_owned().expect("no file descriptor")
}

/// Casts start and stop one at a time: a client that shares again right after closing would
/// otherwise open the new capture session while the old one is still stopping, and a compositor
/// that renders an initial frame only for the first session on a source would leave the new one
/// waiting for damage a static window never produces. Held inside the blocking pool only, never
/// across an await.
static CAST_TURN: Mutex<()> = Mutex::new(());

/// Stop casts off the executor: `Cast::stop` joins the capture thread, which can wait a frame and
/// PipeWire's teardown. Every path that ends a cast comes through here so none of them stalls zbus.
async fn stop_casts(casts: Vec<Cast>) {
    if casts.is_empty() {
        return;
    }
    blocking::unblock(move || {
        let _turn = lock(&CAST_TURN);
        casts.into_iter().for_each(Cast::stop)
    })
    .await;
}

/// The unique bus name a call came from; empty off a bus, which no NameOwnerChanged ever names.
pub(crate) fn sender(hdr: &zbus::message::Header<'_>) -> String {
    hdr.sender().map(|s| s.to_string()).unwrap_or_default()
}

/// A request with its `Request` object served, from before its box to its answer.
struct Open {
    /// The unique name that made it.
    name: String,
    /// The program whose leaving the bus closes the box ([`Frontend::follow`]).
    follows: Option<String>,
    app_id: String,
    sandboxed: bool,
    cancel: Arc<AtomicBool>,
    /// It has a box open or may open one; false for a screencast start until [`Held::opens_box`].
    boxed: bool,
    /// Dropped by [`Ledger::let_in`] to end the wait for a box.
    waits: Option<async_channel::Sender<()>>,
    /// The program that asked left the bus and the box stays up without it ([`OnLeave::Stay`]).
    left: bool,
    /// It asks whether the app may go on without a window.
    background: bool,
}

/// An end of a sandboxed app's request that makes the app wait once it comes too often: the request
/// may have mapped a dialog that took the keyboard, and a new one is free to take it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Ending {
    /// The app or the frontend closed it.
    Closed,
    /// The person said no.
    Refused,
}

impl Ending {
    const BOTH: &[Ending] = &[Ending::Closed, Ending::Refused];

    /// How many within how long hold the app off, which is also its first wait.
    fn limit(self) -> (usize, Duration) {
        match self {
            Ending::Closed => (3, Duration::from_secs(10)),
            Ending::Refused => (5, Duration::from_secs(60)),
        }
    }
}

/// The requests served now, and how sandboxed apps' last ones ended.
#[derive(Default)]
struct Ledger {
    open: Vec<Open>,
    /// By app id, so that a new process or connection of the app starts no new count.
    ended: Vec<(String, Ending, Instant)>,
    /// An app id held off: until when, and the wait that set it.
    held_off: HashMap<(String, Ending), (Instant, Duration)>,
    changed: Option<async_channel::Sender<()>>,
}

impl Ledger {
    fn at(&self, cancel: &Arc<AtomicBool>) -> Option<usize> {
        self.open.iter().position(|o| Arc::ptr_eq(&o.cancel, cancel))
    }

    fn request(&mut self, cancel: &Arc<AtomicBool>) -> Option<&mut Open> {
        let i = self.at(cancel)?;
        Some(&mut self.open[i])
    }

    /// The requests `app_id` has open, with a box or without, but the box it left up.
    fn of_app(&self, app_id: &str, boxed: bool) -> usize {
        let of_app = |o: &&Open| o.boxed == boxed && o.app_id == app_id && !o.left;
        self.open.iter().filter(of_app).count()
    }

    /// Whether one more request of `app_id` may come in, with a box or without.
    fn has_room(&self, app_id: &str, boxed: bool) -> bool {
        let of_app = self.of_app(app_id, boxed);
        let boxes = || self.open.iter().filter(|o| o.boxed).count();
        match boxed {
            true => boxes() < REQUESTS && (app_id.is_empty() || of_app < REQUESTS_PER_APP),
            false => of_app < UNBOXED_PER_APP,
        }
    }

    /// Gives the starts that wait the boxes there is room for, in the order they came, and ends the
    /// wait of those that were closed or whose app is held off.
    fn let_in(&mut self) {
        for i in 0..self.open.len() {
            let o = &self.open[i];
            if o.waits.is_none() {
                continue;
            }
            let (app, closed) = (o.app_id.clone(), o.cancel.load(Ordering::SeqCst));
            let endings = if o.sandboxed { Ending::BOTH } else { &[] };
            let held_off = endings.iter().any(|e| self.held_off(&app, *e, Instant::now()));
            let boxes = self.of_app(&app, true);
            // The answer to a box still open may be the no that holds the app off.
            let settled = endings.iter().all(|e| self.ended(&app, *e) + boxes < e.limit().0);
            if held_off {
                log::warn!("refusing the box of a start of {app:?}: held off");
            }
            if closed || held_off || settled && self.has_room(&app, true) {
                self.open[i].boxed = !closed && !held_off;
                self.open[i].waits = None;
            }
        }
    }

    fn ended(&self, app: &str, ending: Ending) -> usize {
        self.ended.iter().filter(|(a, e, _)| a == app && *e == ending).count()
    }

    /// Wakes the listener of [`Frontend::changes`].
    fn tell(&self) {
        if let Some(c) = &self.changed {
            let _ = c.try_send(());
        }
    }

    /// Whether sandboxed `app` waits at `now` for its requests that ended in `ending`. A wait that
    /// starts within [`QUIET`] of the last one is twice as long, up to [`HOLD_OFF_MAX`].
    fn held_off(&mut self, app: &str, ending: Ending, now: Instant) -> bool {
        let since = |t: Instant| now.saturating_duration_since(t);
        self.ended.retain(|(_, e, t)| since(*t) < e.limit().1);
        self.held_off.retain(|_, (until, _)| since(*until) < QUIET);
        let key = (app.to_owned(), ending);
        let last = self.held_off.get(&key).copied();
        if last.is_some_and(|(until, _)| now < until) {
            return true;
        }
        let (most, window) = ending.limit();
        if self.ended(app, ending) < most {
            return false;
        }
        let wait = last.map_or(window, |(_, w)| (w * 2).min(HOLD_OFF_MAX));
        self.held_off.insert(key, (now + wait, wait));
        true
    }
}

type Requests = Arc<Mutex<Ledger>>;

/// The most requests with a box of one app id, and of all together: a box takes the keyboard. An
/// app with no id and the one box an app left up ([`Frontend::leave`]) count toward the total only.
const REQUESTS_PER_APP: usize = 2;
const REQUESTS: usize = 8;
/// The most starts one app id may have under way that wait for a box or need none; each of the
/// latter can hold a thread of the blocking pool while it waits for [`CAST_TURN`].
const UNBOXED_PER_APP: usize = 32;
const QUIET: Duration = Duration::from_secs(60);
const HOLD_OFF_MAX: Duration = Duration::from_secs(300);

/// The unique name that owns `FRONTEND`, kept current by `watch_frontends`.
#[derive(Clone, Default)]
pub(crate) struct Frontend {
    owner: Arc<Mutex<Option<String>>>,
    conn: Arc<std::sync::OnceLock<zbus::Connection>>,
    identities: Arc<reprisebus::peer::Identities>,
    requests: Requests,
}

/// A call [`Frontend::check`] let through, and the unique name it came from.
pub(crate) struct Caller {
    frontend: Frontend,
    name: String,
}

impl Caller {
    /// Until the guard drops, the caller's leaving the bus sets `cancel`, at once when it left
    /// before this. xdg-desktop-portal answers the app Other for an Err.
    fn hold(
        &self,
        cancel: &Arc<AtomicBool>,
        app_id: &str,
        sandboxed: bool,
        endings: &[Ending],
        boxed: bool,
    ) -> zbus::fdo::Result<Held> {
        self.hold_at(cancel, app_id, sandboxed, endings, boxed, Instant::now())
    }

    fn hold_at(
        &self,
        cancel: &Arc<AtomicBool>,
        app_id: &str,
        sandboxed: bool,
        endings: &[Ending],
        boxed: bool,
        now: Instant,
    ) -> zbus::fdo::Result<Held> {
        let mut ledger = lock(&self.frontend.requests);
        let sandboxed = sandboxed && !app_id.is_empty();
        let held_off = sandboxed && endings.iter().any(|e| ledger.held_off(app_id, *e, now));
        if held_off || !ledger.has_room(app_id, boxed) {
            log::warn!(
                "refusing a request for {app_id:?}: {} open in all, held off: {held_off}",
                ledger.open.len()
            );
            return Err(zbus::fdo::Error::LimitsExceeded(format!(
                "{app_id:?} has too many requests open, or just closed or refused"
            )));
        }
        ledger.open.push(Open {
            name: self.name.clone(),
            follows: None,
            app_id: app_id.to_owned(),
            sandboxed,
            cancel: cancel.clone(),
            boxed,
            waits: None,
            left: false,
            background: false,
        });
        ledger.tell();
        drop(ledger);
        if !self.frontend.owns(&self.name) {
            cancel.store(true, Ordering::SeqCst);
        }
        let refused = AtomicBool::new(false);
        Ok(Held { requests: self.frontend.requests.clone(), cancel: cancel.clone(), refused })
    }
}

/// Keeps a request's cancel flag in [`Frontend`]'s list while its dialog is up.
pub(crate) struct Held {
    requests: Requests,
    cancel: Arc<AtomicBool>,
    refused: AtomicBool,
}

impl Held {
    /// Waits until the request may open its box, which counts from there on; false when it was
    /// closed or its app is held off.
    async fn opens_box(&self) -> bool {
        let (waits, turn) = async_channel::bounded::<()>(1);
        {
            let mut ledger = lock(&self.requests);
            match ledger.request(&self.cancel) {
                Some(o) if !o.boxed => o.waits = Some(waits),
                o => return o.is_some(),
            }
            ledger.let_in();
        }
        let _ = turn.recv().await;
        lock(&self.requests).request(&self.cancel).is_some_and(|o| o.boxed)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut ledger = lock(&self.requests);
        let Some(i) = ledger.at(&self.cancel) else {
            return;
        };
        let o = ledger.open.remove(i);
        ledger.tell();
        let ending = match (o.cancel.load(Ordering::SeqCst), self.refused.load(Ordering::SeqCst)) {
            (true, _) => Some(Ending::Closed),
            (false, true) => Some(Ending::Refused),
            (false, false) => None,
        };
        if let Some(e) = ending.filter(|_| o.sandboxed && o.boxed) {
            ledger.ended.push((o.app_id, e, Instant::now()));
        }
        ledger.let_in();
    }
}

impl Frontend {
    fn set(&self, owner: Option<String>) {
        *lock(&self.owner) = owner;
    }

    /// Cancel every request `name` made, or that follows it, that still has a dialog up.
    fn cancel_requests_of(&self, name: &str) {
        let ours = |o: &&Open| o.name == name || o.follows.as_deref() == Some(name);
        let mut ledger = lock(&self.requests);
        for o in ledger.open.iter().filter(ours) {
            o.cancel.store(true, Ordering::SeqCst);
        }
        ledger.let_in();
    }

    /// Close the box of `cancel`'s request `handle` once the program that asked leaves the bus: the
    /// frontend holds its own Close back while a location, screenshot or background box is up.
    fn follow(&self, cancel: &Arc<AtomicBool>, handle: &str) {
        let mut ledger = lock(&self.requests);
        if let Some(o) = ledger.request(cancel) {
            o.follows = trusted::request_sender(handle);
        }
    }

    /// Keep the box of `cancel`'s request up without the program that asked. Of the boxes its app
    /// left, only the one asked for last stays.
    fn leave(&self, cancel: &Arc<AtomicBool>) {
        let mut ledger = lock(&self.requests);
        let Some(o) = ledger.request(cancel) else {
            return;
        };
        o.left = true;
        let app_id = o.app_id.clone();
        let of_app = |o: &&Open| o.left && o.app_id == app_id;
        for o in ledger.open.iter().filter(of_app).rev().skip(1) {
            o.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// The sandboxed apps that a box may be up for; the background question is none.
    fn asking(&self) -> Vec<String> {
        let ledger = lock(&self.requests);
        let asking = ledger.open.iter().filter(|o| o.sandboxed && !o.background);
        asking.map(|o| o.app_id.clone()).collect()
    }

    /// Wakes after requests open or end, for one listener.
    fn changes(&self) -> async_channel::Receiver<()> {
        let (tx, rx) = async_channel::bounded(1);
        lock(&self.requests).changed = Some(tx);
        rx
    }

    /// Whether the app behind request or session `handle` may run in a sandbox: true unless the
    /// sender the frontend names in it runs on the host. A Flatpak and a host program with the
    /// same desktop id get the same app id, so their remembered grants are told apart by this.
    pub(crate) async fn sandboxed_app(&self, handle: &str) -> bool {
        let sender = trusted::request_sender(handle).or_else(|| trusted::session_sender(handle));
        match (self.conn.get(), sender) {
            (Some(c), Some(s)) => !matches!(
                reprisebus::peer::app_identity(c, &s).await,
                reprisebus::peer::AppIdentity::Host { .. }
            ),
            _ => true,
        }
    }

    /// The pid behind the sender the frontend names in request `handle`.
    pub(crate) async fn requester_pid(&self, handle: &str) -> Option<u32> {
        trusted::pid_of(self.conn.get()?, &trusted::request_sender(handle)?).await
    }

    /// Whether the sender the frontend names in request `handle` is off the bus; false when the bus
    /// does not say.
    async fn requester_left(&self, handle: &str) -> bool {
        let there =
            async { reprisebus::on_bus(self.conn.get()?, &trusted::request_sender(handle)?).await };
        there.await == Some(false)
    }

    /// Store and serve a session of `kind` for the caller in `hdr`, in place of an older one at
    /// `handle`; the response code of its CreateSession.
    async fn open_session(
        &self,
        conn: &zbus::Connection,
        sessions: &Sessions,
        hdr: &zbus::message::Header<'_>,
        handle: &ObjectPath<'_>,
        kind: SessionKind,
    ) -> zbus::fdo::Result<u32> {
        let (owner, key) = (sender(hdr), handle.as_str());
        let data = SessionData::new(owner.clone(), kind);
        let old = sessions.lock().unwrap().insert(key.to_string(), data);
        if let Some(mut s) = old {
            stop_casts(s.take_casts()).await;
        }
        let session = Session { path: handle.clone().into(), sessions: sessions.clone() };
        conn.object_server().at(handle.clone(), session).await?;
        match frontend_left(conn, self, sessions, &owner, key).await {
            true => Ok(RESPONSE_OTHER),
            false => Ok(RESPONSE_OK),
        }
    }

    /// Whether `name` owns `FRONTEND` as `watch_frontends` last heard.
    pub(crate) fn owns(&self, name: &str) -> bool {
        lock(&self.owner).as_deref() == Some(name)
    }

    /// AccessDenied unless the call came from xdg-desktop-portal: app ids, restore data and handles
    /// are taken on its word only. The owner of `FRONTEND` must also run outside any sandbox, since
    /// a sandboxed app may hold that name while xdg-desktop-portal does not.
    pub(crate) async fn check(&self, hdr: &zbus::message::Header<'_>) -> zbus::fdo::Result<Caller> {
        let cached = lock(&self.owner).clone();
        let sender = hdr.sender().map(|s| s.as_str());
        let conn = self.conn.get();
        let (owner, verdict) = check_refreshing(sender, cached.clone(), || async {
            match conn {
                Some(c) => reprisebus::name_owner(c, FRONTEND).await,
                None => None,
            }
        })
        .await;
        self.replace(&cached, owner);
        verdict?;
        let identity = match (conn, sender) {
            (Some(c), Some(s)) => self.identities.of(c, s).await,
            _ => reprisebus::peer::AppIdentity::Unknown,
        };
        match identity {
            reprisebus::peer::AppIdentity::Host { .. } => {
                Ok(Caller { frontend: self.clone(), name: sender.unwrap_or_default().to_string() })
            }
            _ => Err(zbus::fdo::Error::AccessDenied(format!(
                "{} owns {FRONTEND} but runs in a sandbox, or can't be told apart from one",
                sender.unwrap_or("a peer without a name")
            ))),
        }
    }

    /// Take `owner` as the frontend's owner unless the cache moved off `cached` meanwhile: a
    /// NameOwnerChanged that `watch_frontends` stored is newer than the owner read before it.
    fn replace(&self, cached: &Option<String>, owner: Option<String>) {
        let mut held = lock(&self.owner);
        if *held == *cached {
            *held = owner;
        }
    }
}

/// `check_frontend` against `cached`, then once more against the owner `refresh` reads off the
/// bus: the frontend's NameOwnerChanged is not ordered against its first call. Returns the
/// owner the verdict used.
async fn check_refreshing<F: std::future::Future<Output = Option<String>>>(
    sender: Option<&str>,
    cached: Option<String>,
    refresh: impl FnOnce() -> F,
) -> (Option<String>, zbus::fdo::Result<()>) {
    if check_frontend(sender, cached.as_deref()).is_ok() {
        return (cached, Ok(()));
    }
    let owner = refresh().await;
    let verdict = check_frontend(sender, owner.as_deref());
    (owner, verdict)
}

/// AccessDenied unless the call came from `owner`.
pub(crate) fn check_owner(
    hdr: &zbus::message::Header<'_>,
    owner: Option<&str>,
) -> zbus::fdo::Result<()> {
    check_frontend(hdr.sender().map(|s| s.as_str()), owner)
}

fn check_frontend(sender: Option<&str>, owner: Option<&str>) -> zbus::fdo::Result<()> {
    if reprisebus::sent_by(sender, owner) {
        Ok(())
    } else {
        Err(zbus::fdo::Error::AccessDenied(format!(
            "{} may not call {BUS_NAME}",
            sender.unwrap_or("a peer without a name")
        )))
    }
}

/// End a session already taken out of the map: cancel its dialog, stop its cast, signal `Closed`
/// and take its object off the bus. The EIS client and the capture object go with `data`.
pub(crate) async fn end_session(conn: &zbus::Connection, key: &str, data: Option<SessionData>) {
    if let Some(mut s) = data {
        for c in s.picking.drain(..) {
            c.store(true, Ordering::SeqCst);
        }
        stop_casts(s.take_casts()).await;
    }
    if let Ok(emitter) = SignalEmitter::new(conn, key) {
        let _ = Session::closed(&emitter).await;
    }
    let _ = conn.object_server().remove::<Session, _>(key).await;
}

fn take_owned_by(
    sessions: &mut HashMap<String, SessionData>,
    owner: &str,
) -> Vec<(String, SessionData)> {
    sessions.extract_if(|_, s| s.owner == owner).collect()
}

async fn owner_changes(conn: &zbus::Connection) -> zbus::Result<zbus::fdo::NameOwnerChangedStream> {
    zbus::fdo::DBusProxy::new(conn).await?.receive_name_owner_changed().await
}

/// Follow `FRONTEND` to its owner, and cancel every dialog and end every session and inhibition
/// of a frontend that left the bus (xdg-desktop-portal restarted or crashed), since nothing else
/// would ever close them.
async fn watch_frontends(
    conn: zbus::Connection,
    mut changes: zbus::fdo::NameOwnerChangedStream,
    frontend: Frontend,
    sessions: Sessions,
    inhibits: inhibit::Shared,
) {
    use futures_lite::StreamExt;
    while let Some(sig) = changes.next().await {
        let Ok(args) = sig.args() else { continue };
        if args.name() == FRONTEND {
            let owner = args.new_owner().as_ref().map(|o| o.to_string());
            inhibits.frontend_owner(owner.as_deref());
            frontend.set(owner);
        }
        if args.new_owner().is_some() {
            continue;
        }
        frontend.cancel_requests_of(args.name());
        let gone = take_owned_by(&mut sessions.lock().unwrap(), args.name());
        for (key, data) in gone {
            log::info!("Session {key}: {} left the bus", args.name());
            end_session(&conn, &key, Some(data)).await;
        }
        inhibit::release_owned_by(&conn, &inhibits, args.name()).await;
    }
}

/// Err unless `path` names an object below `prefix`: a handle anywhere
/// else (`PATH`, say) would put our object over one we serve.
pub(crate) fn check_handle(path: &ObjectPath<'_>, prefix: &str) -> zbus::fdo::Result<()> {
    match path.as_str().strip_prefix(prefix) {
        Some(rest) if !rest.is_empty() => Ok(()),
        _ => Err(zbus::fdo::Error::InvalidArgs(format!("{path} is not under {prefix}"))),
    }
}

pub(crate) fn check_session(session_handle: &ObjectPath<'_>) -> zbus::fdo::Result<()> {
    check_handle(session_handle, SESSION_PREFIX)
}

/// What a box does once the program that asked for it leaves the bus. The frontend sends the same
/// Close for that as for a request the program takes back, which always closes the box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OnLeave {
    /// The answer gives the program something: the box closes.
    Close,
    /// The answer is for the frontend or us to act on, never for the program: the box stays for the
    /// person who asked for it, one for each app ([`Frontend::leave`]).
    Stay,
}

/// The `Request` object at a call's handle, until [`Served::end`]. A call that awaits anything
/// before its box serves this first: the app has the handle already, and a Close may come.
pub(crate) struct Served<'a> {
    server: &'a zbus::ObjectServer,
    handle: ObjectPath<'a>,
    cancel: Arc<AtomicBool>,
    frontend: Frontend,
    sandboxed: bool,
    /// The program that asked, for the compositor.
    asker: Asker,
    /// Its pid when it runs on the host and the frontend knows no app id for it: it left the scope
    /// it was launched in, as Chromium's browsers do.
    unnamed: Option<u32>,
    held: Held,
}

impl<'a> Served<'a> {
    /// For a box that asks the person's leave. A no to it is counted by [`Served::refused`].
    pub(crate) async fn new(
        server: &'a zbus::ObjectServer,
        handle: &ObjectPath<'a>,
        asker: &Caller,
        app_id: &str,
    ) -> zbus::fdo::Result<Served<'a>> {
        Self::start(server, handle, asker, app_id, true).await
    }

    /// [`Served::new`], but with `boxed` false it counts as one without a box, and awaits
    /// [`Held::opens_box`] before it opens one.
    async fn start(
        server: &'a zbus::ObjectServer,
        handle: &ObjectPath<'a>,
        asker: &Caller,
        app_id: &str,
        boxed: bool,
    ) -> zbus::fdo::Result<Served<'a>> {
        let (close, both) = (OnLeave::Close, Ending::BOTH);
        Self::serve(REQUEST_PREFIX, server, handle, asker, app_id, close, both, boxed).await
    }

    pub(crate) fn handle(&self) -> &str {
        self.handle.as_str()
    }

    /// For the background question, a call the frontend makes of its own, whose handles it puts
    /// below `prefix`.
    pub(crate) async fn under(
        prefix: &str,
        server: &'a zbus::ObjectServer,
        handle: &ObjectPath<'a>,
        asker: &Caller,
        app_id: &str,
    ) -> zbus::fdo::Result<Served<'a>> {
        let (close, endings) = (OnLeave::Close, &[Ending::Closed]);
        let served =
            Self::serve(prefix, server, handle, asker, app_id, close, endings, true).await?;
        if let Some(o) = lock(&asker.frontend.requests).request(&served.cancel) {
            o.background = true;
        }
        Ok(served)
    }

    #[allow(clippy::too_many_arguments)]
    async fn serve(
        prefix: &str,
        server: &'a zbus::ObjectServer,
        handle: &ObjectPath<'a>,
        asker: &Caller,
        app_id: &str,
        on_leave: OnLeave,
        endings: &[Ending],
        boxed: bool,
    ) -> zbus::fdo::Result<Served<'a>> {
        check_handle(handle, prefix)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let request = Request {
            cancel: cancel.clone(),
            on_leave,
            path: handle.to_string(),
            frontend: asker.frontend.clone(),
        };
        // A second call with a served handle fails: its `end` would take the first call's down.
        if server.at(handle.clone(), request).await?.is_some() {
            return Err(zbus::fdo::Error::Failed(format!("{handle} is in use")));
        }
        // Asked once the Request is served, so a Close meanwhile lands on it.
        let confined = asker.frontend.sandboxed_app(handle.as_str()).await;
        let sandboxed = !app_id.is_empty() && confined;
        let held = match asker.hold(&cancel, app_id, sandboxed, endings, boxed) {
            Ok(h) => h,
            Err(e) => {
                let _ = server.remove::<Request, _>(handle).await;
                return Err(e);
            }
        };
        // No Close comes for a program that left before this call, and one that came before `hold`
        // had no ledger entry to mark.
        if on_leave == OnLeave::Close {
            asker.frontend.follow(&cancel, handle.as_str());
        }
        if asker.frontend.requester_left(handle.as_str()).await {
            match on_leave {
                OnLeave::Close => cancel.store(true, Ordering::SeqCst),
                OnLeave::Stay => asker.frontend.leave(&cancel),
            }
        }
        let pid = asker.frontend.requester_pid(handle.as_str()).await;
        let unnamed = pid.filter(|_| app_id.is_empty() && !confined);
        let app_id = (!app_id.is_empty()).then(|| app_id.to_owned());
        Ok(Served {
            server,
            handle: handle.clone(),
            asker: Asker { pid, app_id, unlocks: false },
            held,
            cancel,
            frontend: asker.frontend.clone(),
            sandboxed,
            unnamed,
        })
    }

    /// Whether the app that asked runs sandboxed; false for an empty app id.
    pub(crate) fn sandboxed(&self) -> bool {
        self.sandboxed
    }

    pub(crate) fn closed(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// The person said no: it counts toward the app's wait, unless the request was closed.
    pub(crate) fn refused(&self) {
        self.held.refused.store(true, Ordering::SeqCst);
    }

    /// `dialog`'s answer, or None without running it once the request is closed.
    pub(crate) async fn ask<T: Send + 'static>(
        &self,
        session: Option<(&Sessions, &str)>,
        dialog: impl FnOnce(Arc<AtomicBool>) -> T + Send + 'static,
    ) -> Option<T> {
        match self.closed() {
            true => None,
            false => Some(self.run(session, dialog).await),
        }
    }

    /// Run `dialog` in the blocking pool with the flag a Close sets. With `session` (the map
    /// and a key), that session's `picking` holds the flag meanwhile, so its Close cancels too.
    async fn run<T: Send + 'static>(
        &self,
        session: Option<(&Sessions, &str)>,
        dialog: impl FnOnce(Arc<AtomicBool>) -> T + Send + 'static,
    ) -> T {
        let picking = |f: &dyn Fn(&mut Vec<Arc<AtomicBool>>)| {
            if let Some((sessions, key)) = session
                && let Some(s) = sessions.lock().unwrap().get_mut(key)
            {
                f(&mut s.picking);
            }
        };
        picking(&|p| p.push(self.cancel.clone()));
        let (cancel, asker, unnamed) = (self.cancel.clone(), self.asker.clone(), self.unnamed);
        let out =
            blocking::unblock(move || dialog::asked_for(asker, unnamed, || dialog(cancel))).await;
        picking(&|p| p.retain(|c| !Arc::ptr_eq(c, &self.cancel)));
        out
    }

    pub(crate) async fn end(self) {
        let _ = self.server.remove::<Request, _>(&self.handle).await;
    }
}

/// For the file dialog and Open With, which people cancel on purpose: a cancel counts for no wait,
/// and [`Ending::Refused`] holds none off. A Close before the box is up answers `T::default()`.
pub(crate) async fn with_owned_request<T: Default + Send + 'static>(
    server: &zbus::ObjectServer,
    handle: &ObjectPath<'_>,
    asker: &Caller,
    app_id: &str,
    (link, parent_window): (&inputlink::Link, &str),
    on_leave: OnLeave,
    dialog: impl FnOnce(Option<String>, Arc<AtomicBool>) -> T + Send + 'static,
) -> zbus::fdo::Result<T> {
    let endings = &[Ending::Closed];
    let request =
        Served::serve(REQUEST_PREFIX, server, handle, asker, app_id, on_leave, endings, true)
            .await?;
    let owner =
        dialog::Parent::resolve(&asker.frontend, link, request.handle(), parent_window).await;
    let parent = owner.handle.clone();
    let out = request.ask(None, move |cancel| dialog(parent, cancel)).await;
    request.end().await;
    Ok(out.unwrap_or_default())
}

/// Called once a call stored session `key` for `owner`: when `owner` no longer owns `FRONTEND`,
/// `watch_frontends` may have swept before the session landed, so `owner`'s sessions end here
/// and `key`'s object goes. True when they did.
async fn frontend_left(
    conn: &zbus::Connection,
    frontend: &Frontend,
    sessions: &Sessions,
    owner: &str,
    key: &str,
) -> bool {
    if frontend.owns(owner) {
        return false;
    }
    log::info!("Session {key}: {owner} left the bus while it opened");
    let gone = take_owned_by(&mut sessions.lock().unwrap(), owner);
    for (k, data) in gone {
        end_session(conn, &k, Some(data)).await;
    }
    end_session(conn, key, None).await;
    true
}

#[derive(DeserializeDict, Type)]
#[zvariant(signature = "a{sv}")]
struct SelectSourcesOptions {
    types: Option<u32>,
    #[allow(dead_code)]
    multiple: Option<bool>,
    cursor_mode: Option<u32>,
    restore_data: Option<(String, u32, OwnedVariant)>,
    persist_mode: Option<u32>,
}

#[derive(SerializeDict, Type, Clone)]
#[zvariant(signature = "a{sv}")]
pub(crate) struct StreamProps {
    position: Option<(i32, i32)>,
    size: (i32, i32),
    source_type: u32,
    mapping_id: Option<String>,
    #[zvariant(rename = "pipewire-serial")]
    pipewire_serial: u64,
}

#[derive(Default, SerializeDict, Type)]
#[zvariant(signature = "a{sv}")]
struct StartResults {
    streams: Vec<(u32, StreamProps)>,
    persist_mode: u32,
    restore_data: Option<(String, u32, OwnedVariant)>,
}

struct SessionData {
    /// The unique bus name of the frontend that created it: the session
    /// ends when that name leaves the bus.
    owner: String,
    /// The cancel flags of the Start or BindShortcuts dialogs up on it; Close sets them so
    /// the dialogs go away with the session.
    picking: Vec<Arc<AtomicBool>>,
    kind: SessionKind,
}

/// The ScreenCast side of a session: what SelectSources chose and the
/// casts Start made from it, one per stream. On a RemoteDesktop session `types` stays 0
/// until ScreenCast.SelectSources runs on it.
#[derive(Default)]
struct CastState {
    /// The app a Start went live for.
    app_id: String,
    types: u32,
    cursor_mode: u32,
    persist_mode: u32,
    restore: Option<Restore>,
    /// The share its casts go on with, or that a later session may go on with.
    allowed: Option<Box<shares::Held>>,
    casts: Vec<Cast>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Restore {
    /// A picture Remember was ticked for, and its grant's id in [`grants::Grants`].
    Remembered(Target, String),
    /// The id of a share allowed without Remember, in [`shares::Shares`].
    Allowed(String),
}

/// The log's word for it, without an allowed share's id.
impl std::fmt::Debug for Restore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Restore::Remembered(t, _) => write!(f, "remembered {t:?}"),
            Restore::Allowed(_) => f.write_str("allowed"),
        }
    }
}

enum SessionKind {
    ScreenCast(CastState),
    RemoteDesktop(Box<remotedesktop::RemoteSession>),
    InputCapture(inputcapture::CaptureSession),
    GlobalShortcuts(globalshortcuts::ShortcutsSession),
}

impl SessionData {
    fn new(owner: String, kind: SessionKind) -> Self {
        SessionData { owner, picking: Vec::new(), kind }
    }

    fn screencast(&self) -> Option<&CastState> {
        match &self.kind {
            SessionKind::ScreenCast(c) => Some(c),
            SessionKind::RemoteDesktop(r) => Some(&r.screencast),
            SessionKind::InputCapture(_) | SessionKind::GlobalShortcuts(_) => None,
        }
    }

    fn screencast_mut(&mut self) -> Option<&mut CastState> {
        match &mut self.kind {
            SessionKind::ScreenCast(c) => Some(c),
            SessionKind::RemoteDesktop(r) => Some(&mut r.screencast),
            SessionKind::InputCapture(_) | SessionKind::GlobalShortcuts(_) => None,
        }
    }

    fn remote_mut(&mut self) -> Option<&mut remotedesktop::RemoteSession> {
        match &mut self.kind {
            SessionKind::RemoteDesktop(r) => Some(r),
            _ => None,
        }
    }

    fn capture(&self) -> Option<&inputcapture::CaptureSession> {
        match &self.kind {
            SessionKind::InputCapture(c) => Some(c),
            _ => None,
        }
    }

    fn capture_mut(&mut self) -> Option<&mut inputcapture::CaptureSession> {
        match &mut self.kind {
            SessionKind::InputCapture(c) => Some(c),
            _ => None,
        }
    }

    fn take_casts(&mut self) -> Vec<Cast> {
        (self.screencast_mut()).map_or_else(Vec::new, |s| std::mem::take(&mut s.casts))
    }
}

type Sessions = Arc<Mutex<HashMap<String, SessionData>>>;

struct ScreenCast {
    sessions: Sessions,
    frontend: Frontend,
    link: inputlink::Link,
    screens: Arc<dyn Screens>,
    lock: inhibit::Shared,
    grants: grants::Grants,
}

/// How long a Start from the installed recorder waits for the compositor's grant, which the
/// compositor sends as it starts the recorder but which may arrive after the Start.
const GRANT_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// None unless `pid` runs the installed screen recorder and the compositor granted it a start
/// (`trusted::Grants`): the dialog asks then.
async fn recorder_granted(pid: u32, link: &inputlink::Link) -> Option<trusted::Granted> {
    if !trusted::runs_recorder(pid) {
        return None;
    }
    let until = std::time::Instant::now() + GRANT_WAIT;
    loop {
        if let Some(granted) = link.take_recorder_grant(pid) {
            return Some(granted);
        }
        if std::time::Instant::now() >= until {
            log::info!("Start: recorder {pid} has no grant from the compositor; asking");
            return None;
        }
        async_io::Timer::after(std::time::Duration::from_millis(50)).await;
    }
}

/// Version 5 adds the streams' `mapping_id`, 6 their `pipewire-serial`.
const SCREENCAST_VERSION: u32 = 6;

#[zbus::interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl ScreenCast {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        SCREENCAST_VERSION
    }

    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        SOURCE_MONITOR | SOURCE_WINDOW
    }

    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        CURSOR_HIDDEN | CURSOR_EMBEDDED | CURSOR_METADATA
    }

    async fn create_session(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        _app_id: String,
        _options: HashMap<String, Variant<'_>>,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<(u32, Results)> {
        self.frontend.check(&hdr).await?;
        check_session(&session_handle)?;
        self.grants.ready().await;
        let kind = SessionKind::ScreenCast(CastState {
            types: SOURCE_MONITOR,
            cursor_mode: CURSOR_HIDDEN,
            ..Default::default()
        });
        let opened = self.frontend.open_session(conn, &self.sessions, &hdr, &session_handle, kind);
        Ok((opened.await?, Results::new()))
    }

    async fn select_sources(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        app_id: String,
        options: SelectSourcesOptions,
    ) -> zbus::fdo::Result<(u32, Results)> {
        self.frontend.check(&hdr).await?;
        // A remote desktop session's picture came with SelectDevices, and the frontend sends it
        // no token here.
        let restore = match options.restore_data.as_ref() {
            None => None,
            Some(d) => Some(match restored_share(d, &app_id) {
                Some(Restore::Remembered(_, id))
                    if !(self.grants).claim(stops::Kind::Screen, &app_id, &id).await =>
                {
                    None
                }
                r => r,
            }),
        };
        let mut sessions = self.sessions.lock().unwrap();
        let Some(s) =
            sessions.get_mut(session_handle.as_str()).and_then(SessionData::screencast_mut)
        else {
            return Ok((RESPONSE_OTHER, Results::new()));
        };
        s.types = options.types.unwrap_or(SOURCE_MONITOR) & (SOURCE_MONITOR | SOURCE_WINDOW);
        s.cursor_mode = options.cursor_mode.unwrap_or(CURSOR_HIDDEN);
        s.persist_mode = options.persist_mode.unwrap_or(0);
        if let Some(r) = restore {
            s.restore = r;
        }
        if s.types == 0 {
            return Ok((RESPONSE_OTHER, Results::new()));
        }
        Ok((RESPONSE_OK, Results::new()))
    }

    #[allow(clippy::too_many_arguments)]
    async fn start(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        app_id: String,
        parent_window: String,
        _options: HashMap<String, Variant<'_>>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<(u32, StartResults)> {
        let asker = self.frontend.check(&hdr).await?;
        let key = session_handle.to_string();
        let request = Served::start(server, &handle, &asker, &app_id, false).await?;
        let caller = trusted::session_caller(conn, &key).await;
        let granted = match caller {
            Some(pid) => recorder_granted(pid, &self.link).await,
            None => None,
        };
        let pick = match granted {
            Some(granted) => {
                log::info!("Start: the screen recorder starts without the dialog");
                Pick::Recorder(granted)
            }
            None => Pick::Ask,
        };
        let mut owner = None;
        let parent = async {
            let resolved = dialog::Parent::resolve(
                &self.frontend,
                &self.link,
                request.handle(),
                &parent_window,
            );
            owner.insert(resolved.await).handle.clone()
        };
        // A share is only allowed on while the compositor can say that the user stopped it.
        let going_on = self.link.tells_stops().then_some(&*self.lock);
        let started = pick_and_cast(
            &self.sessions,
            &request,
            conn,
            &key,
            &app_id,
            parent,
            pick,
            &self.link,
            &self.screens,
            going_on,
            stops::Kind::Screen,
            &self.grants,
        );
        let started = started.await;
        request.end().await;
        match started {
            Ok(st) => Ok((
                RESPONSE_OK,
                StartResults {
                    streams: st.streams,
                    persist_mode: st.persist_mode,
                    restore_data: st.restore_data,
                },
            )),
            Err(code) => Ok((code, StartResults::default())),
        }
    }
}

/// The persist mode Start grants: what the app asked for (at most 2,
/// until revoked) when the user ticked Remember, else 0.
pub(crate) fn granted_persist(requested: u32, remember: bool) -> u32 {
    if remember { requested.min(2) } else { 0 }
}

pub(crate) struct Started {
    pub(crate) streams: Vec<(u32, StreamProps)>,
    /// The target the restore token names; None unless persisted.
    pub(crate) remembered: Option<Target>,
    pub(crate) persist_mode: u32,
    pub(crate) restore_data: Option<(String, u32, OwnedVariant)>,
}

/// How Start picks what to capture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// A remembered target, else the share dialog: one stream.
    Ask,
    /// The remote desktop server's pick, with no dialog and not remembered: [`every_screen`], a
    /// stream each. The compositor tells its capture apart (`Wayland::connect_capture`).
    All,
    /// [`Pick::All`] in lock mode: the outputs made for the client, in this order, cast as
    /// virtual screens.
    Remote(Vec<String>),
    /// Reprise's screen recorder: every screen, or the window the compositor named, with no dialog
    /// and not remembered, its capture marked for the compositor (`Wayland::connect_capture`).
    Recorder(trusted::Granted),
}

/// What the share dialog offers besides the targets.
pub(crate) struct Offer {
    app: AskingApp,
    remember: bool,
    /// The remembered target of a share the person stopped: picked, with Remember ticked, as the
    /// dialog opens.
    kept: Option<Target>,
    /// The picture is one a remote control start shares.
    kind: stops::Kind,
}

/// Where Start lists what a share can pick from, asks for it and casts it: [`LiveScreens`] in the
/// portal.
pub(crate) trait Screens: Send + Sync {
    /// [`Listed`] for `desk`. Blocking.
    fn list(&self, desk: Option<&[String]>) -> Result<Listed, String>;
    /// The compositor's own list of its windows; empty when it does not answer. Blocking.
    fn windows(&self) -> Vec<AppWindow>;
    /// The share dialog over `entries`, modal on `parent`: the target picked and whether Remember
    /// was ticked, None when it was cancelled. Blocking.
    fn ask(
        &self,
        turn: picker::Turn<'static>,
        app_id: &str,
        entries: Vec<picker::Entry>,
        offer: Offer,
        parent: Option<String>,
        cancel: Arc<AtomicBool>,
    ) -> Option<(Target, bool)>;
    /// [`Cast::start`]. Blocking.
    fn cast(
        &self,
        target: Target,
        cursor: cast::CursorMode,
        capturer: cast::Capturer,
        app: String,
    ) -> Result<Cast, String>;
}

/// The compositor's outputs and windows, cast through PipeWire.
pub(crate) struct LiveScreens;

impl Screens for LiveScreens {
    fn list(&self, desk: Option<&[String]>) -> Result<Listed, String> {
        let mut wl = Wayland::connect()?;
        Ok((on_desk(wl.numbered_outputs(), desk), wl.toplevels()))
    }

    fn windows(&self) -> Vec<AppWindow> {
        app_windows()
    }

    fn ask(
        &self,
        turn: picker::Turn<'static>,
        app_id: &str,
        entries: Vec<picker::Entry>,
        offer: Offer,
        parent: Option<String>,
        cancel: Arc<AtomicBool>,
    ) -> Option<(Target, bool)> {
        let at = |t: Target| entries.iter().position(|e| e.target == t);
        let kept = offer.kept.and_then(at);
        let preselect = kept.or_else(|| lastpick::load(app_id).and_then(at));
        let asks = match offer.kind {
            stops::Kind::Screen => inputlink::Asks::Permission(app_id.into()),
            stops::Kind::Control => inputlink::Asks::Control(app_id.into()),
        };
        let picked = picker::pick(
            turn,
            picker::Purpose::Share,
            offer.app,
            asks,
            entries,
            preselect,
            offer.remember.then_some(kept.is_some()),
            None,
            None,
            parent,
            cancel,
        )?;
        lastpick::save(app_id, &picked.target);
        Some((picked.target, picked.remember))
    }

    fn cast(
        &self,
        target: Target,
        cursor: cast::CursorMode,
        capturer: cast::Capturer,
        app: String,
    ) -> Result<Cast, String> {
        Cast::start(target, cursor, capturer, app)
    }
}

/// Start's pick and casts. `parent` yields the share picker's parent and is awaited only when the
/// picker comes up ([`picker_parent`]). `going_on` holds the shares allowed without Remember that a
/// program may go on with; None lets it go on with none and allows none. A remembered target asks
/// where the person's Stop left the app's permission of `kind` asking ([`stops`]).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn pick_and_cast(
    sessions: &Sessions,
    request: &Served<'_>,
    conn: &zbus::Connection,
    key: &str,
    app_id: &str,
    parent: impl Future<Output = Option<String>>,
    pick: Pick,
    link: &inputlink::Link,
    screens: &Arc<dyn Screens>,
    going_on: Option<&inhibit::Inhibits>,
    kind: stops::Kind,
    grants: &grants::Grants,
) -> Result<Started, u32> {
    let (types, cursor_mode, persist_mode, restore) = {
        let sessions = sessions.lock().unwrap();
        let Some(s) = sessions.get(key).and_then(SessionData::screencast) else {
            return Err(RESPONSE_OTHER);
        };
        (s.types, s.cursor_mode, s.persist_mode, s.restore.clone())
    };
    let going_on = (going_on.filter(|_| pick == Pick::Ask))
        .and_then(|shares| Some((shares, shares::Asker::of(app_id, key)?)));
    let stops_link = (pick == Pick::Ask).then_some(link);
    let mut stops = stops_link.map(|l| l.stops().count(app_id));
    let mut kept = None;
    // Remote control's Start answers for its own permission.
    let mut grant_id = match &restore {
        Some(Restore::Remembered(_, id)) if kind == stops::Kind::Screen => Some(id.clone()),
        _ => None,
    };
    let (restore, held) = match restore {
        Some(Restore::Remembered(t, _)) => match stops_link {
            Some(l) if l.asks_again(kind, app_id).await => {
                // Remote control's Start holds its whole grant itself.
                if kind == stops::Kind::Screen {
                    l.stops().hold(kind, app_id, Some(lastpick::encode(&t)));
                }
                kept = Some(t);
                (None, None)
            }
            _ => (Some(t), None),
        },
        Some(Restore::Allowed(id)) => {
            let held = (going_on.as_ref())
                .and_then(|(shares, asker)| shares.claim_share(&id, asker, cursor_mode));
            (held.as_ref().map(|h| h.picture().target.clone()), held)
        }
        None => (None, None),
    };
    let app = app_id.to_string();
    let capturer = match pick {
        Pick::Ask => cast::Capturer::App(app_id.to_string()),
        Pick::All | Pick::Remote(_) => cast::Capturer::RemoteDesktop,
        Pick::Recorder(_) => cast::Capturer::Recorder,
    };
    let session = Some((sessions, key));
    let desk = link.lock_mode_screens();
    let listed = {
        let (desk, screens) = (desk.clone(), screens.clone());
        request.ask(None, move |_| screens.list(desk.as_deref()))
    };
    let listed = match listed.await {
        Some(Ok(l)) => l,
        None => return Err(RESPONSE_CANCELLED),
        Some(Err(e)) => {
            log::warn!("Start: {e}");
            return Err(RESPONSE_OTHER);
        }
    };
    let (restore, held) = match held {
        Some(h) if !h.picture().is_listed(&listed) => {
            h.end();
            (None, None)
        }
        held => (restore, held),
    };
    let asks = needs_dialog(&pick, restore.as_ref(), &listed.0, &listed.1);
    if asks && !request.held.opens_box().await {
        return Err(RESPONSE_OTHER);
    }
    let parent = picker_parent((sessions, key), &pick, restore.as_ref(), &listed, parent).await?;
    let id = app_id.to_string();
    let asking = request.run(None, move |_| crate::remotedesktop::asking(&id)).await;
    let app_name = asking.name.clone();
    let picking = screens.clone();
    let kept = kept.or_else(|| grant_target(&stops_link?.stops().held(kind, app_id)?));
    let offer = Offer { app: asking, kind, remember: persist_mode > 0, kept };
    let chosen = request.ask(session, move |cancel| {
        choose(&*picking, types, restore, &app, offer, parent, cancel, pick, desk, listed)
    });
    let chosen = match chosen.await {
        Some(Ok(Some(c))) => c,
        None | Some(Ok(None)) => {
            request.refused();
            return Err(RESPONSE_CANCELLED);
        }
        Some(Err(e)) => {
            log::warn!("Start: {e}");
            return Err(RESPONSE_OTHER);
        }
    };
    if chosen.asked {
        stops = stops_link.map(|l| l.stops().count(app_id));
    }
    // A program that goes on with a share was not remembered now.
    let mut remembered = (chosen.remembered.clone()).filter(|_| held.is_none());
    if kind == stops::Kind::Screen && chosen.asked && persist_mode > 0 {
        let prior = grant_id.take();
        if remembered.is_some() {
            grant_id = grants.give(kind, app_id, prior).await;
            remembered = remembered.filter(|_| grant_id.is_some());
        } else if let Some(id) = prior {
            grants.drop_one(kind, app_id, &id).await;
        }
    }
    // The frontend dropped the token as this start used it, so a Stop on the way leaves the
    // permission here. Remote control's Start does so for its whole grant.
    let unasked = (chosen.remembered.as_ref())
        .filter(|_| kind == stops::Kind::Screen && !chosen.asked && held.is_none())
        .map(lastpick::encode);
    let hold_stopped = |l: &inputlink::Link| {
        if let Some(grant) = &unasked {
            l.stops().hold(kind, app_id, Some(grant.clone()));
        }
    };
    // Lock mode may have begun while the dialog was up.
    let desk = link.lock_mode_screens();
    if let Some(t) = off_desk(chosen.targets.iter().map(|(t, _)| t), desk.as_deref()) {
        log::info!("Start: {t:?} shows only this computer's lock now");
        return Err(RESPONSE_OTHER);
    }
    let targets: Vec<_> = chosen.targets.iter().map(|(t, _)| t.clone()).collect();
    let screens = screens.clone();
    let mut casts = match blocking::unblock(move || {
        let _turn = lock(&CAST_TURN);
        start_each(
            &targets,
            |t| {
                screens.cast(
                    t.clone(),
                    cursor_mode_for(cursor_mode, t),
                    capturer.clone(),
                    app_name.clone(),
                )
            },
            Cast::stop,
        )
    })
    .await
    {
        Ok(c) => c,
        Err(e) => {
            log::warn!("Start: {e}");
            if let Some(l) = stops_link {
                l.stops_heard().await;
                hold_stopped(l);
            }
            return Err(RESPONSE_OTHER);
        }
    };
    let streams = (casts.iter().zip(&chosen.targets))
        .map(|(c, (t, info))| {
            log::info!("Start: node {} of {t:?} for {app_id:?}", c.node_id);
            let size = (c.width, c.height);
            stream_for(c.node_id, c.serial, t, info.as_ref(), size, chosen.virtual_screens)
        })
        .collect();
    let picture = (casts.first()).map(|c| shares::Picture {
        target: c.target.clone(),
        output: c.output,
        cursor_mode,
    });
    let ended: Vec<_> =
        (casts.iter_mut()).filter_map(|c| Some((c.node_id, c.take_ended()?))).collect();
    if let Some(l) = stops_link {
        l.stops_heard().await;
    }
    // A Forget on the way leaves nothing to start from, or to keep.
    let mut forgotten = false;
    if let Some(id) = grant_id.take().filter(|_| held.is_none()) {
        let persist = granted_persist(persist_mode, remembered.is_some());
        grant_id = grants.keep(kind, app_id, &id, persist).await;
        forgotten = grant_id.is_none();
    }
    if forgotten && chosen.asked {
        remembered = None;
    }
    // Remote control's Start answers for its own permission.
    let allowed_again = kind == stops::Kind::Screen && chosen.asked && remembered.is_some();
    // A second Start hands back the session's earlier casts, and a Close of
    // the session or the request, or a Stop of the app, during this one
    // leaves the new casts unkept. Either stops off the lock, since `Cast::stop` joins its thread.
    let mut token = None;
    let (replaced, unkept) = {
        // The share begins under the sessions' lock, so whatever ends it either comes first and
        // leaves it unbegun, or finds this session under it (`close_ended`).
        let mut sessions = sessions.lock().unwrap();
        let session = (sessions.get_mut(key))
            .and_then(SessionData::screencast_mut)
            .filter(|_| !request.closed() && (chosen.asked || !forgotten))
            .filter(|_| match stops_link.zip(stops) {
                Some((l, n)) => l.stops().begin(kind, app_id, n, allowed_again),
                None => true,
            });
        let allowed = match (&session, held) {
            (None, _) => None,
            (Some(_), Some(mut h)) => {
                let output = picture.as_ref().and_then(|p| p.output);
                h.begin(output).then_some(Some(h))
            }
            (Some(_), None) if persist_mode > 0 && remembered.is_none() => {
                Some((going_on.zip(picture)).and_then(|((s, asker), p)| s.allow_share(asker, p)))
            }
            (Some(_), None) => Some(None),
        };
        match session.zip(allowed) {
            Some((s, allowed)) => {
                token = (allowed.as_ref()).map(|h| format!("{ALLOWED}{}", h.id()));
                s.allowed = allowed.map(Box::new);
                s.app_id = app_id.to_string();
                (std::mem::replace(&mut s.casts, casts), None)
            }
            None => (Vec::new(), Some(casts)),
        }
    };
    // Allowed, but not to be remembered any more.
    if kind == stops::Kind::Screen
        && chosen.asked
        && !allowed_again
        && let Some(l) = stops_link
    {
        l.stops().hold(kind, app_id, None);
    }
    // The frontend keeps mode 1 in memory for the program's bus connection.
    let persist_mode = match token {
        Some(_) => persist_mode.min(1),
        None => granted_persist(persist_mode, remembered.is_some()),
    };
    let remembered = remembered.filter(|_| persist_mode > 0);
    let restore_data = (token.filter(|_| persist_mode > 0))
        .map(|grant| restore_data(app_id, &grant))
        .or_else(|| {
            let what = lastpick::encode(remembered.as_ref()?);
            Some(kept_data(app_id, &grant_id?, &what))
        });
    stop_casts(replaced).await;
    if let Some(casts) = unkept {
        if let Some(l) = stops_link.filter(|_| !forgotten) {
            hold_stopped(l);
        }
        stop_casts(casts).await;
        return Err(RESPONSE_CANCELLED);
    }
    // The compositor can end a cast on its own (the window closed,
    // the output went); the frontend hears of it as a Closed session.
    for (node_id, ended) in ended {
        zruntime::spawn(cast_ended(
            conn.clone(),
            sessions.clone(),
            key.to_string(),
            node_id,
            ended,
        ))
        .detach();
    }
    Ok(Started { streams, remembered, persist_mode, restore_data })
}

/// Start a cast for each target in turn, or none: when one fails, the ones started before it stop.
fn start_each<C>(
    targets: &[Target],
    mut start: impl FnMut(&Target) -> Result<C, String>,
    stop: impl FnMut(C),
) -> Result<Vec<C>, String> {
    let mut started = Vec::with_capacity(targets.len());
    for t in targets {
        match start(t) {
            Ok(c) => started.push(c),
            Err(e) => {
                started.into_iter().for_each(stop);
                return Err(e);
            }
        }
    }
    Ok(started)
}

/// The Start result for cast `node` of `target`: an output's logical position and size, else the
/// cast's own size in pixels. An output is a monitor unless `virtual_screen`.
fn stream_for(
    node: u32,
    serial: u64,
    target: &Target,
    output: Option<&wayland::OutputInfo>,
    cast_size: (u32, u32),
    virtual_screen: bool,
) -> (u32, StreamProps) {
    let pixels = (cast_size.0 as i32, cast_size.1 as i32);
    let screen = if virtual_screen { SOURCE_VIRTUAL } else { SOURCE_MONITOR };
    let (source_type, position, mapping_id, size) = match (target, output) {
        (Target::Output(name), Some(o)) => {
            (screen, Some((o.x, o.y)), Some(name.clone()), (o.width, o.height))
        }
        (Target::Output(name), None) => (screen, None, Some(name.clone()), pixels),
        (Target::Toplevel(_), _) => (SOURCE_WINDOW, None, None, pixels),
    };
    (node, StreamProps { position, size, source_type, mapping_id, pipewire_serial: serial })
}

/// Wait for cast `node_id` under `key` to end and, if the session still holds it (the compositor
/// stopped it, not a Close from the frontend), close the session the way `Session::close` would:
/// signal `Closed` and take the object off the bus. The share it went on with ends too. A Close
/// from the frontend removes the session first, so the thread's end then finds nothing to do.
async fn cast_ended(
    conn: zbus::Connection,
    sessions: Sessions,
    key: String,
    node_id: u32,
    ended: std::sync::mpsc::Receiver<()>,
) {
    blocking::unblock(move || {
        let _ = ended.recv();
    })
    .await;
    let gone = {
        let mut map = sessions.lock().unwrap();
        let ours = (map.get(&key).and_then(SessionData::screencast))
            .is_some_and(|s| s.casts.iter().any(|c| c.node_id == node_id));
        ours.then(|| map.remove(&key)).flatten()
    };
    let Some(data) = gone else {
        return;
    };
    log::info!("Session {key}: the cast ended");
    let ended = allowed_id(&data).map(String::from);
    if let Some(s) = data.screencast().and_then(|s| s.allowed.as_ref()) {
        s.end();
    }
    end_session(&conn, &key, Some(data)).await;
    close_ended(&conn, &sessions, ended.as_slice()).await;
}

/// The id of the share `s` goes on with.
fn allowed_id(s: &SessionData) -> Option<&str> {
    Some(s.screencast()?.allowed.as_ref()?.id())
}

/// Close every session going on with one of the shares `ended`, already ended.
async fn close_ended(conn: &zbus::Connection, sessions: &Sessions, ended: &[String]) {
    let gone: Vec<_> = (sessions.lock().unwrap())
        .extract_if(|_, s| allowed_id(s).is_some_and(|id| ended.iter().any(|e| e == id)))
        .collect();
    for (key, data) in gone {
        log::info!("Session {key}: the share it went on with ended");
        end_session(conn, &key, Some(data)).await;
    }
}

/// End an app's shares, the sessions under them and its remote control, as the user stops it.
async fn follow_stops(
    conn: zbus::Connection,
    sessions: Sessions,
    lock: inhibit::Shared,
    link: inputlink::Link,
) {
    let stops = link.app_stops();
    while let Ok(app) = stops.recv().await {
        let ended = lock.shares.end_app(&app);
        let control: Vec<_> = (sessions.lock().unwrap())
            .extract_if(|_, s| s.remote_mut().is_some_and(|r| r.controls_for(&app)))
            .collect();
        log::info!(
            "sharing with {app:?} stopped; {} shares and {} remote control sessions end",
            ended.len(),
            control.len()
        );
        // Closing waits for casts that start or stop, and the next Stop must not.
        let (conn, sessions) = (conn.clone(), sessions.clone());
        zruntime::spawn(async move {
            for (key, data) in control {
                log::info!("Session {key}: its remote control was stopped");
                end_session(&conn, &key, Some(data)).await;
            }
            close_ended(&conn, &sessions, &ended).await;
        })
        .detach();
    }
}

/// The cursor mode to capture with: metadata only for an output (a window has no cursor session; it
/// falls back to hidden, which is what the mode shows without a cursor session).
fn cursor_mode_for(requested: u32, target: &Target) -> cast::CursorMode {
    if requested & CURSOR_METADATA != 0 && matches!(target, Target::Output(_)) {
        cast::CursorMode::Metadata
    } else if requested & CURSOR_EMBEDDED != 0 {
        cast::CursorMode::Embedded
    } else {
        cast::CursorMode::Hidden
    }
}

/// What a restore token names, for `app_id` only.
fn restored_share(data: &(String, u32, OwnedVariant), app_id: &str) -> Option<Restore> {
    if let Some(id) = restored_grant(data, app_id)?.strip_prefix(ALLOWED) {
        return Some(Restore::Allowed(id.to_string()));
    }
    let (id, grant) = kept_grant(data, app_id)?;
    Some(Restore::Remembered(grant_target(grant)?, id.to_string()))
}

fn grant_target(grant: &str) -> Option<Target> {
    match remotedesktop::parse_grant(grant) {
        Some((_, target)) => target,
        None => lastpick::decode(grant),
    }
}

pub(crate) fn restore_data(app_id: &str, grant: &str) -> (String, u32, OwnedVariant) {
    (RESTORE_VENDOR.to_string(), RESTORE_VERSION, owned(format!("{app_id}:{grant}")))
}

/// The token of a grant the person remembered, listed in [`grants::Grants`] under `id`.
pub(crate) fn kept_data(app_id: &str, id: &str, what: &str) -> (String, u32, OwnedVariant) {
    restore_data(app_id, &format!("{KEPT}{id}:{what}"))
}

/// The grant in one of our current tokens issued to `app_id`. An app id
/// holds no `:`, so the first one ends it.
pub(crate) fn restored_grant<'a>(
    data: &'a (String, u32, OwnedVariant),
    app_id: &str,
) -> Option<&'a str> {
    if data.0 != RESTORE_VENDOR || data.1 != RESTORE_VERSION {
        return None;
    }
    let (app, grant) = as_str(&data.2)?.split_once(':')?;
    (app == app_id).then_some(grant)
}

/// The id and what it allows of a token the person remembered, issued to `app_id`.
pub(crate) fn kept_grant<'a>(
    data: &'a (String, u32, OwnedVariant),
    app_id: &str,
) -> Option<(&'a str, &'a str)> {
    restored_grant(data, app_id)?.strip_prefix(KEPT)?.split_once(':')
}

/// The vendor, version and text of a token as the permission store holds it.
fn stored_token<'a>(v: &'a Variant<'a>) -> Option<(&'a str, u32, &'a str)> {
    match v {
        Variant::Variant(inner) => stored_token(inner),
        Variant::Structure(s) => match s.fields() {
            [vendor, Variant::U32(version), text] => {
                Some((as_str(vendor)?, *version, as_str(text)?))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether a token in the store is this portal's, of any version.
pub(crate) fn is_ours(v: &Variant<'_>) -> bool {
    stored_token(v).is_some_and(|(vendor, ..)| vendor == RESTORE_VENDOR)
}

/// The app id, the grant's id and what it allows of a remembered token in the store.
pub(crate) fn stored_grant<'a>(v: &'a Variant<'a>) -> Option<(&'a str, &'a str, &'a str)> {
    let (vendor, version, text) = stored_token(v)?;
    if vendor != RESTORE_VENDOR || version != RESTORE_VERSION {
        return None;
    }
    let (app, grant) = text.split_once(':')?;
    let (id, what) = grant.strip_prefix(KEPT)?.split_once(':')?;
    Some((app, id, what))
}

fn as_str<'a>(v: &'a Variant<'a>) -> Option<&'a str> {
    match v {
        Variant::Str(s) => Some(s.as_str()),
        Variant::Variant(inner) => as_str(inner),
        _ => None,
    }
}

/// What Start captures: the targets in stream order with each output's info, and the target
/// Remember was ticked for.
struct Chosen {
    targets: Vec<(Target, Option<wayland::OutputInfo>)>,
    remembered: Option<Target>,
    /// The share dialog picked it.
    asked: bool,
    virtual_screens: bool,
}

/// The outputs [`on_desk`] for `desk` and the toplevels a share can pick from.
pub(crate) type Listed = (Vec<wayland::OutputInfo>, Vec<wayland::ToplevelInfo>);

/// The share picker's parent: `resolve`, awaited only when [`needs_dialog`] holds for `listed`.
/// Cancelled when the session at `key` closed meanwhile: its Close had no picker to cancel yet.
async fn picker_parent(
    (sessions, key): (&Sessions, &str),
    pick: &Pick,
    restore: Option<&Target>,
    (outputs, toplevels): &Listed,
    resolve: impl Future<Output = Option<String>>,
) -> Result<Option<String>, u32> {
    let parent = match needs_dialog(pick, restore, outputs, toplevels) {
        true => resolve.await,
        false => None,
    };
    match sessions.lock().unwrap().contains_key(key) {
        true => Ok(parent),
        false => Err(RESPONSE_CANCELLED),
    }
}

/// Pick what to capture ([`choose_from`]) from `listed`; the share dialog is modal on `parent`
/// and offers Remember as `offer` says. Blocking; runs off the bus thread.
#[allow(clippy::too_many_arguments)]
fn choose(
    screens: &dyn Screens,
    types: u32,
    restore: Option<Target>,
    app_id: &str,
    offer: Offer,
    parent: Option<String>,
    cancel: Arc<AtomicBool>,
    pick: Pick,
    desk: Option<Vec<String>>,
    listed: Listed,
) -> Result<Option<Chosen>, String> {
    let (mut outputs, mut toplevels) = listed;
    let mut turn = None;
    if needs_dialog(&pick, restore.as_ref(), &outputs, &toplevels) {
        let Some(t) = picker::turn(&cancel) else {
            return Ok(None);
        };
        turn = Some(t);
        // Another picker may have been up meanwhile: list what is there now.
        (outputs, toplevels) = screens.list(desk.as_deref())?;
    }
    choose_from(pick, types, &outputs, &toplevels, restore, |mut entries| {
        set_window_icons(&mut entries, &toplevels, &screens.windows(), dialog::has_icon());
        let Some(turn) = turn else {
            log::error!("Start: the share dialog came up without its turn, answering Cancel");
            return None;
        };
        screens.ask(turn, app_id, entries, offer, parent, cancel)
    })
}

/// Only [`Pick::Ask`] comes to `dialog`, with the share dialog's rows, and only when its remembered
/// target is gone. None when the dialog is cancelled.
fn choose_from(
    pick: Pick,
    types: u32,
    outputs: &[wayland::OutputInfo],
    toplevels: &[wayland::ToplevelInfo],
    restore: Option<Target>,
    dialog: impl FnOnce(Vec<picker::Entry>) -> Option<(Target, bool)>,
) -> Result<Option<Chosen>, String> {
    let screens = match &pick {
        Pick::Ask => None,
        Pick::All => Some(every_screen(outputs)),
        Pick::Remote(names) => Some(named_screens(names, outputs)?),
        Pick::Recorder(trusted::Granted::Screens) => Some(outputs.to_vec()),
        Pick::Recorder(trusted::Granted::Window(id)) => {
            let window = Target::Toplevel(id.clone());
            if !still_there(&window, outputs, toplevels) {
                return Err("the window to record is gone".into());
            }
            return Ok(Some(Chosen {
                targets: vec![(window, None)],
                remembered: None,
                asked: false,
                virtual_screens: false,
            }));
        }
    };
    if let Some(screens) = screens {
        if screens.is_empty() {
            return Err("no output to share".into());
        }
        let targets =
            (screens.into_iter()).map(|o| (Target::Output(o.name.clone()), Some(o))).collect();
        return Ok(Some(Chosen {
            targets,
            remembered: None,
            asked: false,
            virtual_screens: matches!(pick, Pick::Remote(_)),
        }));
    }
    let info_for = |t: &Target| match t {
        Target::Output(n) => outputs.iter().find(|o| &o.name == n).cloned(),
        Target::Toplevel(_) => None,
    };
    if let Some(t) = restore
        && still_there(&t, outputs, toplevels)
    {
        return Ok(Some(Chosen {
            targets: vec![(t.clone(), info_for(&t))],
            remembered: Some(t),
            asked: false,
            virtual_screens: false,
        }));
    }
    let entries = share_entries(types, outputs, toplevels);
    if entries.is_empty() {
        return Err("nothing to share".into());
    }
    let Some((t, remember)) = dialog(entries) else {
        return Ok(None);
    };
    Ok(Some(Chosen {
        targets: vec![(t.clone(), info_for(&t))],
        remembered: remember.then_some(t),
        asked: true,
        virtual_screens: false,
    }))
}

/// Whether [`choose_from`] asks the share dialog: [`Pick::Ask`] with no remembered target still
/// among `outputs` and `toplevels`.
fn needs_dialog(
    pick: &Pick,
    restore: Option<&Target>,
    outputs: &[wayland::OutputInfo],
    toplevels: &[wayland::ToplevelInfo],
) -> bool {
    *pick == Pick::Ask && !restore.is_some_and(|t| still_there(t, outputs, toplevels))
}

/// Whether remembered target `t` is among `outputs` and `toplevels`.
fn still_there(
    t: &Target,
    outputs: &[wayland::OutputInfo],
    toplevels: &[wayland::ToplevelInfo],
) -> bool {
    match t {
        Target::Output(n) => outputs.iter().any(|o| &o.name == n),
        Target::Toplevel(i) => toplevels.iter().any(|w| &w.identifier == i),
    }
}

/// The outputs a picker offers and a screenshot takes: every one, or in lock mode only
/// `lock_screens`, those the compositor made for the remote client
/// ([`inputlink::Link::lock_mode_screens`]). This computer's own screens show only its lock then.
pub(crate) fn on_desk(
    outputs: Vec<wayland::OutputInfo>,
    lock_screens: Option<&[String]>,
) -> Vec<wayland::OutputInfo> {
    match lock_screens {
        Some(names) => (outputs.into_iter()).filter(|o| names.contains(&o.name)).collect(),
        None => outputs,
    }
}

/// The first of `targets` that is an output [`on_desk`] leaves out for `lock_screens`.
pub(crate) fn off_desk<'a>(
    targets: impl IntoIterator<Item = &'a Target>,
    lock_screens: Option<&[String]>,
) -> Option<&'a Target> {
    let names = lock_screens?;
    (targets.into_iter()).find(|t| matches!(t, Target::Output(n) if !names.contains(n)))
}

/// The outputs called `names`, in that order; Err when one is not there.
fn named_screens(
    names: &[String],
    outputs: &[wayland::OutputInfo],
) -> Result<Vec<wayland::OutputInfo>, String> {
    (names.iter())
        .map(|n| {
            let found = outputs.iter().find(|o| &o.name == n).cloned();
            found.ok_or_else(|| format!("no output {n}"))
        })
        .collect()
}

/// The outputs a trusted session shares, [`origin_output`] first, then top to bottom and left to
/// right. One at a negative position has no EIS region and is left out, unless that leaves none.
fn every_screen(outputs: &[wayland::OutputInfo]) -> Vec<wayland::OutputInfo> {
    let placed: Vec<_> = (outputs.iter()).filter(|o| o.x >= 0 && o.y >= 0).cloned().collect();
    let mut shared = if placed.is_empty() { outputs.to_vec() } else { placed };
    let primary = origin_output(&shared).map(|o| o.name.clone());
    shared.sort_by_key(|o| (Some(&o.name) != primary.as_ref(), o.y, o.x));
    shared
}

/// The output whose top-left is the layout origin, else the top-left-most: the topmost, and of
/// those the leftmost.
fn origin_output(outputs: &[wayland::OutputInfo]) -> Option<&wayland::OutputInfo> {
    (outputs.iter().find(|o| (o.x, o.y) == (0, 0)))
        .or_else(|| outputs.iter().min_by_key(|o| (o.y, o.x)))
}

/// The share dialog's rows: the outputs and the windows `types` asks for.
/// "1. DELL U2412M (1920x1080)": a screen by its number and name from
/// [`wayland::Wayland::numbered_outputs`], with its size in pixels.
fn screen_label(o: &wayland::OutputInfo) -> String {
    reprisekit::tr!(
        "picker-screen",
        number = o.number.to_string(),
        name = o.label.as_str(),
        width = o.pixels.0.to_string(),
        height = o.pixels.1.to_string()
    )
}

pub(crate) fn share_entries(
    types: u32,
    outputs: &[wayland::OutputInfo],
    toplevels: &[wayland::ToplevelInfo],
) -> Vec<picker::Entry> {
    let mut entries = Vec::new();
    if types & SOURCE_MONITOR != 0 {
        for o in outputs {
            entries.push(picker::Entry {
                label: screen_label(o),
                icon: picker::SCREEN_ICON.into(),
                screen: true,
                target: Target::Output(o.name.clone()),
            });
        }
    }
    if types & SOURCE_WINDOW != 0 {
        let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
        for w in toplevels {
            // A toplevel with no title is a hidden helper surface (the
            // gtk portal keeps one), and our own dialogs are not on offer.
            if w.identifier.is_empty() || w.title.is_empty() || w.app_id == APP_ID {
                continue;
            }
            entries.push(picker::Entry {
                label: w.title.clone(),
                icon: reprisefs::apps::AppId::new(&w.app_id)
                    .and_then(|a| reprisefs::apps::icon_for_app_id(&apps, &a))
                    .unwrap_or("")
                    .to_string(),
                screen: false,
                target: Target::Toplevel(w.identifier.clone()),
            });
        }
    }
    entries
}

/// The compositor's own list of its windows; empty when it does not answer. Blocking.
pub(crate) fn app_windows() -> Vec<AppWindow> {
    reprisebus::tray::windows_by_app()
        .inspect_err(|e| log::info!("the compositor's windows: {e}"))
        .unwrap_or_default()
}

/// Whether `entry` is an installed web app's: its browser starts it by the site's id or address,
/// and its name is the site's choice.
fn is_web_app(entry: &reprisefs::apps::AppEntry) -> bool {
    (entry.exec_line.split_whitespace())
        .any(|arg| arg.starts_with("--app-id=") || arg.starts_with("--app="))
}

/// The program `pid` by its desktop entry, found by the windows it shows: its own entry where it
/// is a browser that shows web apps too, None where it is not clear which one that is. Blocking.
fn window_app(
    windows: &[AppWindow],
    pid: u32,
    apps: impl FnOnce() -> Vec<reprisefs::apps::AppEntry>,
) -> Option<AskingApp> {
    let mut ids: Vec<_> = (windows.iter().filter(|w| w.pid == pid))
        .filter_map(|w| reprisefs::apps::AppId::new(&w.app_id))
        .collect();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return None;
    }
    let apps = apps();
    let mut entries: Vec<_> = (ids.iter())
        .filter_map(|id| reprisefs::apps::entry_for_app_id(&apps, id, |_| true))
        .collect();
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    entries.dedup_by(|a, b| a.id == b.id);
    if ids.len() > 1 {
        entries.retain(|e| !is_web_app(e));
    }
    match entries.as_slice() {
        [only] => Some(AskingApp { name: only.name.clone(), id: only.id.stem().into() }),
        _ => None,
    }
}

/// The icon a window set for itself, as the taskbar shows it, on its row in `entries` in place of
/// its program's where the icon theme `has` it; `toplevels` name the rows' windows, found in
/// `windows` by app id and title.
pub(crate) fn set_window_icons(
    entries: &mut [picker::Entry],
    toplevels: &[wayland::ToplevelInfo],
    windows: &[AppWindow],
    mut has: impl FnMut(&str) -> bool,
) {
    for e in entries {
        let Target::Toplevel(id) = &e.target else {
            continue;
        };
        let shown = (toplevels.iter().find(|t| t.identifier == *id))
            .and_then(|t| windows.iter().find(|w| w.app_id == t.app_id && w.title == t.title));
        // A path would be read as an icon file of the client's choosing.
        let named = shown.filter(|w| !w.icon.is_empty() && !w.icon.contains('/'));
        if let Some(w) = named.filter(|w| has(&w.icon)) {
            e.icon = w.icon.clone();
        }
    }
}

struct Request {
    cancel: Arc<AtomicBool>,
    on_leave: OnLeave,
    path: String,
    frontend: Frontend,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    async fn close(&self, #[zbus(header)] hdr: zbus::message::Header<'_>) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        if self.on_leave == OnLeave::Stay && self.frontend.requester_left(&self.path).await {
            log::info!("Request {}: its program left, the box stays", self.path);
            self.frontend.leave(&self.cancel);
            return Ok(());
        }
        self.cancel.store(true, Ordering::SeqCst);
        lock(&self.frontend.requests).let_in();
        Ok(())
    }
}

struct Session {
    path: OwnedObjectPath,
    sessions: Sessions,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Session")]
impl Session {
    async fn close(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<()> {
        let data = {
            let mut sessions = self.sessions.lock().unwrap();
            let owner = sessions.get(self.path.as_str()).map(|s| s.owner.as_str());
            check_owner(&hdr, owner)?;
            sessions.remove(self.path.as_str())
        };
        end_session(conn, self.path.as_str(), data).await;
        Ok(())
    }

    #[zbus(signal)]
    async fn closed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

/// Serve every interface on a new connection; `BUS_NAME` is requested once `frontend` is known.
async fn serve(
    connection: zbus::connection::Builder<'_>,
    link: inputlink::Link,
    notes: notification::Shared,
    notices: remotenotice::Notices,
    inhibits: inhibit::Shared,
    forget: grants::Forget,
    frontend: &Frontend,
) -> zbus::Result<zbus::Connection> {
    let frontend = || frontend.clone();
    let sessions = forget.sessions.clone();
    connection
        .serve_at(
            PATH,
            ScreenCast {
                sessions: sessions.clone(),
                frontend: frontend(),
                link: link.clone(),
                screens: Arc::new(LiveScreens),
                lock: inhibits.clone(),
                grants: forget.grants.clone(),
            },
        )
        .serve_at(
            PATH,
            screenshot::Screenshot {
                frontend: frontend(),
                link: link.clone(),
                ask: permit::ask,
                lock: inhibits.clone(),
            },
        )
        .serve_at(
            PATH,
            remotedesktop::RemoteDesktop {
                sessions: sessions.clone(),
                link: link.clone(),
                frontend: frontend(),
                grants: forget.grants.clone(),
                notices,
                ask: permit::ask_remote,
                screens: Arc::new(LiveScreens),
            },
        )
        .serve_at(PATH, forget)
        .serve_at(
            PATH,
            savedpdf::SavedPdf {
                host_only: Default::default(),
                follow: |app, name, path| repriseapp::print::follow_saved(app, name, path, || {}),
            },
        )
        .serve_at(
            PATH,
            clipboard::Clipboard {
                sessions: sessions.clone(),
                frontend: frontend(),
                lock: inhibits.clone(),
            },
        )
        .serve_at(
            PATH,
            globalshortcuts::GlobalShortcuts {
                sessions: sessions.clone(),
                link: link.clone(),
                frontend: frontend(),
                config: shortcutconf::read,
                balloons: Default::default(),
                starts: Default::default(),
            },
        )
        .serve_at(
            PATH,
            inputcapture::InputCapture {
                sessions,
                link: link.clone(),
                frontend: frontend(),
                stored: permit::stored,
            },
        )
        .serve_at(PATH, access::Access { frontend: frontend(), link: link.clone() })
        .serve_at(PATH, filechooser::FileChooser { frontend: frontend(), link: link.clone() })
        .serve_at(PATH, appchooser::AppChooser::new(frontend(), link.clone()))
        .serve_at(PATH, notification::Notification { book: notes, frontend: frontend() })
        .serve_at(PATH, inhibit::Inhibit { shared: inhibits.clone(), frontend: frontend() })
        .serve_at(
            PATH,
            background::Background {
                frontend: frontend(),
                link: link.clone(),
                ask: permit::ask_with,
            },
        )
        .serve_at(
            PATH,
            wallpaper::Wallpaper {
                frontend: frontend(),
                link: link.clone(),
                read: wallpaper::read_picture,
                open: Default::default(),
            },
        )
        .serve_at(
            PATH,
            email::Email {
                frontend: frontend(),
                balloons: Default::default(),
                starts: Default::default(),
            },
        )
        .serve_at(
            PATH,
            account::Account { frontend: frontend(), link: link.clone(), whoami: account::whoami },
        )
        .serve_at(
            PATH,
            dynamiclauncher::DynamicLauncher { frontend: frontend(), link: link.clone() },
        )
        .serve_at(
            PATH,
            usb::Usb { frontend: frontend(), link, ask: usb::permit, stored: permit::stored },
        )
        .build()
        .await
}

/// The boxes that run as our own child, by the word that starts each.
const DIALOGS: [(&str, fn()); 5] = [
    ("--pick", picker::run_dialog),
    ("--permit", permit::run_dialog),
    ("--access", access::run_dialog),
    ("--file", filepick::run_dialog),
    ("--appchoose", appchoose::run_dialog),
];

fn main() {
    reprisefs::malloc::pin_mmap_threshold();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let version = env!("CARGO_PKG_VERSION");
    let dialogs = DIALOGS.map(|(word, _)| word);
    if let Some(status) = reprisebus::cmdline::answered("reprise-portal", version, &dialogs, &args)
    {
        std::process::exit(status.into());
    }
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    // A panic in a handler can leave a process that holds the bus name and answers nothing;
    // exiting lets the unit restart.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        std::process::exit(101);
    }));
    repriseapp::decode::draw_svg_icons_in_helper();
    let first = args.first();
    if let Some((_, run)) = DIALOGS.iter().find(|(word, _)| first.is_some_and(|a| a == word)) {
        return run();
    }
    // Serve only a session whose compositor is Reprise, and only as long as it runs (see `owner`).
    // A clean exit without the name leaves dbus-broker waiting for it: every later call hangs.
    let pid = match owner::compositor() {
        Ok(pid) => pid,
        Err(e) => {
            log::warn!("{e}; not serving outside a Reprise session");
            owner::release_frontend();
            std::process::exit(owner::NOT_SERVING);
        }
    };
    reprisebus::journal::started("reprise-portal", option_env!("REPRISE_BUILD"));
    log::info!("serving {BUS_NAME}");
    reprisebus::appearance::watch(|_| ());
    let link = inputlink::Link::start().unwrap_or_else(|e| {
        log::error!(
            "input link: {e}; the compositor offers it only to a portal in /usr/bin or /usr/local/bin"
        );
        std::process::exit(1);
    });
    dialog::tell(link.clone());
    let background_link = link.clone();
    let stops_link = link.clone();
    let sessions: Sessions = Arc::new(Mutex::new(HashMap::new()));
    zbus::block_on(async move {
        let notes = notification::Shared::default();
        let notices = remotenotice::Notices::default();
        let (grants, keeper) = grants::Grants::kept();
        let forget = grants::Forget {
            grants,
            sessions: sessions.clone(),
            stops: link.stops().clone(),
            host_only: Default::default(),
        };
        let inhibits = inhibit::shared();
        let frontend = Frontend::default();
        let fail = |e: zbus::Error| -> ! {
            log::error!("could not serve {BUS_NAME}: {e}");
            std::process::exit(1);
        };
        let conn = serve(
            zbus::connection::Builder::session(),
            link,
            notes.clone(),
            notices.clone(),
            inhibits.clone(),
            forget.clone(),
            &frontend,
        )
        .await
        .unwrap_or_else(|e| fail(e));
        let session_end = inhibit::SessionEnd { shared: inhibits.clone(), compositor: pid };
        conn.object_server().at(PATH, session_end).await.unwrap_or_else(|e| fail(e));
        zruntime::spawn(keeper.run(conn.clone(), sessions.clone())).detach();
        let changes = owner_changes(&conn).await.unwrap_or_else(|e| fail(e));
        let _ = frontend.conn.set(conn.clone());
        let owner = reprisebus::name_owner(&conn, FRONTEND).await;
        inhibits.frontend_owner(owner.as_deref());
        frontend.set(owner);
        conn.request_name(BUS_NAME).await.unwrap_or_else(|e| fail(e));
        inhibits.restarted();
        zruntime::spawn(notification::watch(conn.clone(), notes)).detach();
        zruntime::spawn(remotenotice::watch(conn.clone(), forget, notices)).detach();
        zruntime::spawn(inhibit::watch_lock(conn.clone(), inhibits.clone(), pid)).detach();
        let lock = inhibits.clone();
        zruntime::spawn(follow_stops(conn.clone(), sessions.clone(), lock, stops_link)).detach();
        zruntime::spawn(background::announce(conn.clone(), background_link, frontend.clone()))
            .detach();
        watch_frontends(conn, changes, frontend, sessions, inhibits).await;
        std::future::pending::<()>().await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inputlink::tests::link_on;

    /// Run `dialog` with the `Request` at `handle` served, as a call's box runs.
    async fn with_request<T: Send + 'static>(
        server: &zbus::ObjectServer,
        handle: &ObjectPath<'_>,
        asker: &Caller,
        session: Option<(&Sessions, &str)>,
        dialog: impl FnOnce(Arc<AtomicBool>) -> T + Send + 'static,
    ) -> zbus::fdo::Result<T> {
        let request = Served::new(server, handle, asker, "").await?;
        let out = request.run(session, dialog).await;
        request.end().await;
        Ok(out)
    }

    fn at(name: &str, x: i32, y: i32) -> wayland::OutputInfo {
        wayland::OutputInfo {
            name: name.into(),
            x,
            y,
            width: 1920,
            height: 1080,
            ..Default::default()
        }
    }

    fn no_dialog(_: Vec<picker::Entry>) -> Option<(Target, bool)> {
        panic!("a trusted start shows no dialog")
    }

    #[test]
    fn a_screen_is_offered_by_number_name_and_pixel_size() {
        let screen = |number, name: &str, label: &str| wayland::OutputInfo {
            number,
            label: label.into(),
            pixels: (1920, 1080),
            width: 1280,
            height: 720,
            ..at(name, 0, 0)
        };
        let outputs = [screen(1, "Virtual-1", "QEMU Monitor"), screen(2, "Virtual-2", "Virtual-2")];
        let labels: Vec<String> =
            (share_entries(SOURCE_MONITOR, &outputs, &[]).into_iter()).map(|e| e.label).collect();
        assert_eq!(labels, ["1. QEMU Monitor (1920x1080)", "2. Virtual-2 (1920x1080)"]);
    }

    #[test]
    fn in_lock_mode_a_picker_offers_only_the_remote_screens() {
        let outputs = vec![at("eDP-1", 0, 0), at("REMOTE-1", 1920, 0), at("REMOTE-2", 3840, 0)];
        let names = |o: Vec<wayland::OutputInfo>| o.into_iter().map(|o| o.name).collect::<Vec<_>>();
        assert_eq!(names(on_desk(outputs.clone(), None)), ["eDP-1", "REMOTE-1", "REMOTE-2"]);
        let lock = ["REMOTE-2".to_string(), "REMOTE-1".to_string()];
        assert_eq!(names(on_desk(outputs, Some(&lock))), ["REMOTE-1", "REMOTE-2"]);
    }

    fn app_window(app_id: &str, pid: u32, title: &str, icon: &str) -> AppWindow {
        AppWindow {
            app_id: app_id.into(),
            pid,
            title: title.into(),
            icon: icon.into(),
            ..AppWindow::default()
        }
    }

    #[test]
    fn a_program_without_an_app_id_is_named_by_the_window_it_shows() {
        let apps = || {
            let entry = "[Desktop Entry]\nType=Application\nName=Brave\nExec=brave %U\n";
            let id = "brave-browser.desktop".parse().unwrap();
            vec![reprisefs::apps::parse_desktop(entry, &id).unwrap()]
        };
        let windows = [
            app_window("foot", 40, "~", ""),
            app_window("", 41, "", ""),
            app_window("brave-browser", 41, "Meet", ""),
        ];
        let name = |pid| Some(window_app(&windows, pid, apps)?.name);
        assert_eq!(name(41).as_deref(), Some("Brave"));
        assert_eq!(name(40), None, "no desktop entry");
        assert_eq!(name(42), None, "no window");
    }

    #[test]
    fn a_browser_that_shows_web_apps_too_goes_by_its_own_name() {
        let apps = || {
            let entries = [
                ("brave-browser", "Brave", "brave %U"),
                ("brave-abc-Default", "Your Bank", "brave --app-id=abc"),
                ("brave-xyz-Default", "Chat", "brave --app-id=xyz"),
                ("writer", "Writer", "office --writer"),
                ("calc", "Calc", "office --calc"),
            ];
            Vec::from(entries.map(|(id, name, exec)| {
                let entry =
                    format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n");
                let id = format!("{id}.desktop").parse().unwrap();
                reprisefs::apps::parse_desktop(&entry, &id).unwrap()
            }))
        };
        let name = |ids: &[&str]| {
            let windows: Vec<_> = ids.iter().map(|id| app_window(id, 41, "", "")).collect();
            window_app(&windows, 41, apps)
        };
        let (web, other) = ("brave-abc-Default", "brave-xyz-Default");
        let app = |name: &str, id: &str| Some(AskingApp { name: name.into(), id: id.into() });
        assert_eq!(name(&[web, "brave-browser", "Brave-browser"]), app("Brave", "brave-browser"));
        assert_eq!(name(&[web, web]), app("Your Bank", web), "alone");
        assert_eq!(name(&[web, other]), None, "either may ask");
        assert_eq!(name(&[web, "brave-nightly"]), None, "a window of no entry");
        assert_eq!(name(&["writer", "calc"]), None, "two of its own");
    }

    #[test]
    fn a_window_that_set_an_icon_keeps_it_in_the_share_box() {
        let top = |id: &str, title: &str| wayland::ToplevelInfo {
            identifier: id.into(),
            title: title.into(),
            app_id: "reprise.explorer".into(),
        };
        let toplevels = [
            top("1", "Pictures"),
            top("2", "Recycle Bin"),
            top("3", "x"),
            top("4", "y"),
            top("5", "z"),
        ];
        let entry = |id: &str| picker::Entry {
            label: String::new(),
            icon: "system-file-manager".into(),
            screen: false,
            target: Target::Toplevel(id.into()),
        };
        let mut entries = ["1", "2", "3", "4", "5"].map(entry);
        let shown = |title: &str, icon: &str| app_window("reprise.explorer", 9, title, icon);
        let windows = [
            shown("Recycle Bin", "user-trash"),
            shown("Pictures", "folder"),
            shown("x", ""),
            shown("y", "/tmp/y.png"),
            shown("z", "not-in-the-theme"),
        ];
        let has = |name: &str| name != "not-in-the-theme";
        set_window_icons(&mut entries, &toplevels, &windows, has);
        assert_eq!(
            entries.map(|e| e.icon),
            [
                "folder",
                "user-trash",
                "system-file-manager",
                "system-file-manager",
                "system-file-manager"
            ]
        );
    }

    #[test]
    fn a_pick_is_off_the_desk_when_lock_mode_leaves_out_one_of_its_screens() {
        let edp = Target::Output("eDP-1".into());
        let remote = Target::Output("REMOTE-1".into());
        let window = Target::Toplevel("w1".into());
        let lock = ["REMOTE-1".to_string()];
        assert_eq!(off_desk([&edp, &remote], None), None, "outside lock mode");
        assert_eq!(off_desk([&remote, &window], Some(&lock)), None);
        assert_eq!(off_desk([&remote, &edp], Some(&lock)), Some(&edp));
    }

    fn shared(outputs: &[wayland::OutputInfo]) -> Vec<String> {
        let chosen = choose_from(Pick::All, SOURCE_MONITOR, outputs, &[], None, no_dialog)
            .expect("an output to share")
            .expect("not cancelled");
        let names = chosen.targets.iter().map(|(t, _)| match t {
            Target::Output(n) => n.clone(),
            Target::Toplevel(i) => panic!("a trusted start shares no window, got {i}"),
        });
        names.collect()
    }

    #[test]
    fn a_trusted_start_shares_every_output_in_screen_order() {
        let outputs = [at("DP-2", 1920, 0), at("DP-1", 0, 0)];
        let chosen = choose_from(Pick::All, SOURCE_MONITOR, &outputs, &[], None, no_dialog)
            .unwrap()
            .unwrap();
        assert_eq!(chosen.remembered, None);
        let streams: Vec<_> = (chosen.targets.iter().zip(1..))
            .map(|((t, info), node)| {
                stream_for(node, u64::from(node), t, info.as_ref(), (2, 2), false)
            })
            .collect();
        let nodes: Vec<_> = streams.iter().map(|s| s.0).collect();
        assert_eq!(nodes, [1, 2]);
        let positions: Vec<_> = streams.iter().map(|s| s.1.position).collect();
        assert_eq!(positions, [Some((0, 0)), Some((1920, 0))]);
        let ids: Vec<_> = streams.iter().map(|s| s.1.mapping_id.clone()).collect();
        assert_eq!(ids, [Some("DP-1".into()), Some("DP-2".into())]);
        for (_, s) in &streams {
            assert_eq!(s.size, (1920, 1080), "the logical size");
            assert_eq!(s.source_type, SOURCE_MONITOR);
        }
        let staggered = [at("DP-3", 0, 1080), at("DP-2", 1920, 0), at("DP-1", 0, 0)];
        assert_eq!(shared(&staggered), ["DP-1", "DP-2", "DP-3"], "top, then left");
    }

    #[test]
    fn a_recorder_granted_a_window_gets_that_window_alone_whatever_it_asks_for() {
        let outputs = [at("DP-1", 0, 0)];
        let windows = ["w1", "w2"]
            .map(|id| wayland::ToplevelInfo { identifier: id.into(), ..Default::default() });
        for types in [SOURCE_MONITOR, SOURCE_WINDOW, SOURCE_MONITOR | SOURCE_WINDOW] {
            let pick = Pick::Recorder(trusted::Granted::Window("w2".into()));
            let chosen = choose_from(pick.clone(), types, &outputs, &windows, None, no_dialog)
                .unwrap()
                .unwrap();
            let targets: Vec<Target> = chosen.targets.into_iter().map(|(t, _)| t).collect();
            assert_eq!(targets, [Target::Toplevel("w2".into())]);
            assert!(choose_from(pick, types, &outputs, &windows[..1], None, no_dialog).is_err());
        }
    }

    #[test]
    fn remote_screens_are_cast_as_virtual_and_the_standby_as_a_monitor() {
        let outputs = [at("eDP-1", 0, 0), at("REMOTE-1", 0, 0), at("REMOTE-2", 1920, 0)];
        let source_types = |pick: Pick, outputs: &[wayland::OutputInfo]| -> Vec<u32> {
            let chosen =
                choose_from(pick, SOURCE_MONITOR, outputs, &[], None, no_dialog).unwrap().unwrap();
            let virtual_screens = chosen.virtual_screens;
            (chosen.targets.iter())
                .map(|(t, info)| stream_for(1, 1, t, info.as_ref(), (2, 2), virtual_screens))
                .map(|(_, s)| s.source_type)
                .collect()
        };
        let remote = Pick::Remote(vec!["REMOTE-1".into(), "REMOTE-2".into()]);
        assert_eq!(source_types(remote, &outputs), [SOURCE_VIRTUAL; 2]);
        assert_eq!(
            source_types(Pick::All, &[at("HEADLESS-1", 0, 0)]),
            [SOURCE_MONITOR],
            "the standby screen in show mode"
        );
        assert_eq!(source_types(Pick::All, &outputs), [SOURCE_MONITOR; 3]);
        let missing = Pick::Remote(vec!["REMOTE-3".into()]);
        assert!(
            choose_from(missing, SOURCE_MONITOR, &outputs, &[], None, no_dialog).is_err(),
            "a screen that is not there fails the start"
        );
    }

    #[test]
    fn the_turn_is_taken_exactly_when_the_share_dialog_comes_up() {
        let outputs = [at("DP-1", 0, 0)];
        let gone = Some(Target::Output("DP-9".into()));
        let there = Some(Target::Output("DP-1".into()));
        let cases = [
            (Pick::Ask, None),
            (Pick::Ask, gone.clone()),
            (Pick::Ask, there.clone()),
            (Pick::All, None),
            (Pick::Recorder(trusted::Granted::Screens), gone),
            (Pick::Recorder(trusted::Granted::Window("w1".into())), None),
            (Pick::Remote(vec!["DP-1".into()]), there),
        ];
        for (pick, restore) in cases {
            let needs = needs_dialog(&pick, restore.as_ref(), &outputs, &[]);
            let mut asked = false;
            let name = format!("{pick:?} {restore:?}");
            let _ = choose_from(pick, SOURCE_MONITOR, &outputs, &[], restore, |_| {
                asked = true;
                None
            });
            assert_eq!(needs, asked, "{name}");
        }
    }

    #[test]
    fn a_restored_share_the_picker_skips_exports_no_x11_parent() {
        use crate::inputlink::tests::fake_x11_exports_until;
        const WINDOW: u32 = 0x3a0_0007;
        const LAST: u32 = 1;
        let listed: Listed = (vec![at("DP-1", 0, 0)], Vec::new());
        let gone = Some(Target::Output("DP-9".into()));
        let there = Some(Target::Output("DP-1".into()));
        let cases = [
            (Pick::Ask, None, true),
            (Pick::Ask, gone, true),
            (Pick::Ask, there.clone(), false),
            (Pick::All, None, false),
            (Pick::Remote(vec!["DP-1".into()]), there, false),
        ];
        let sessions: Sessions = Arc::default();
        let session = SessionData::new(":1.5".into(), SessionKind::ScreenCast(Default::default()));
        sessions.lock().unwrap().insert("s".into(), session);
        for (pick, restore, picker) in cases {
            let name = format!("{pick:?} {restore:?}");
            let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            let compositor = fake_x11_exports_until(theirs, LAST);
            let link = link_on(ours);
            let resolve = async {
                drop(link.export_x11(WINDOW, std::process::id()));
                Some("abc".to_string())
            };
            let parent = picker_parent((&sessions, "s"), &pick, restore.as_ref(), &listed, resolve);
            let parent = zbus::block_on(parent).unwrap();
            let _last = link.export_x11(LAST, std::process::id());
            let exported = compositor.join().unwrap();
            match picker {
                true => assert_eq!(
                    (parent.as_deref(), exported),
                    (Some("abc"), vec![WINDOW, LAST]),
                    "{name}: the picker's parent is exported"
                ),
                false => assert_eq!(
                    (parent, exported),
                    (None, vec![LAST]),
                    "{name}: no window is exported before the test's own"
                ),
            }
        }
    }

    #[test]
    fn a_session_closed_while_the_pickers_parent_resolves_cancels_the_start() {
        let listed: Listed = (vec![at("DP-1", 0, 0)], Vec::new());
        let sessions: Sessions = Arc::default();
        let session = SessionData::new(":1.5".into(), SessionKind::ScreenCast(Default::default()));
        sessions.lock().unwrap().insert("s".into(), session);
        let resolve = async {
            sessions.lock().unwrap().remove("s");
            Some("abc".to_string())
        };
        let parent = picker_parent((&sessions, "s"), &Pick::Ask, None, &listed, resolve);
        assert_eq!(zbus::block_on(parent), Err(RESPONSE_CANCELLED));
    }

    #[test]
    fn an_untrusted_start_still_shares_one_stream() {
        let outputs = [at("DP-1", 0, 0), at("DP-2", 1920, 0)];
        let mut offered = Vec::new();
        let chosen = choose_from(Pick::Ask, SOURCE_MONITOR, &outputs, &[], None, |entries| {
            offered = entries.into_iter().map(|e| e.target).collect();
            Some((Target::Output("DP-2".into()), false))
        })
        .unwrap()
        .unwrap();
        let both = [Target::Output("DP-1".into()), Target::Output("DP-2".into())];
        assert_eq!(offered, both);
        assert_eq!(chosen.targets.len(), 1);
        assert_eq!(chosen.targets[0].0, Target::Output("DP-2".into()));
        assert_eq!(chosen.targets[0].1.as_ref().map(|o| (o.x, o.y)), Some((1920, 0)));
        assert_eq!(chosen.remembered, None, "Remember was not ticked");

        let restore = Some(Target::Output("DP-1".into()));
        let chosen = choose_from(Pick::Ask, SOURCE_MONITOR, &outputs, &[], restore, no_dialog)
            .unwrap()
            .unwrap();
        assert_eq!(chosen.targets.len(), 1, "a restored grant is one stream too");
        assert_eq!(chosen.remembered, Some(Target::Output("DP-1".into())));
    }

    #[test]
    fn outputs_at_negative_positions_are_left_out() {
        let outputs =
            [at("DP-3", -1920, 0), at("DP-2", 1920, 0), at("DP-4", 0, -1080), at("DP-1", 0, 0)];
        assert_eq!(shared(&outputs), ["DP-1", "DP-2"]);
    }

    #[test]
    fn every_output_is_shared_when_none_lies_at_a_non_negative_position() {
        let outputs = [at("DP-1", -1920, 0), at("DP-2", -3840, 0)];
        assert_eq!(shared(&outputs), ["DP-2", "DP-1"]);
        let none = choose_from(Pick::All, SOURCE_MONITOR, &[], &[], None, no_dialog);
        assert!(none.is_err(), "no output is an error, not an empty grant");
    }

    #[test]
    fn a_cast_that_fails_to_start_stops_the_ones_started_before_it() {
        let targets: Vec<_> = ["DP-1", "DP-2", "DP-3"].map(|n| Target::Output(n.into())).into();
        let mut started = Vec::new();
        let mut stopped = Vec::new();
        let result = start_each(
            &targets,
            |t| {
                started.push(t.clone());
                match t {
                    Target::Output(n) if n == "DP-2" => Err("no capture".to_string()),
                    t => Ok(t.clone()),
                }
            },
            |c| stopped.push(c),
        );
        assert_eq!(result, Err("no capture".to_string()));
        assert_eq!(started, targets[..2], "DP-3 never starts");
        assert_eq!(stopped, targets[..1], "DP-1 stops again");
        let all = start_each(&targets, |t| Ok::<_, String>(t.clone()), |_| {});
        assert_eq!(all.as_deref(), Ok(&targets[..]));
    }

    #[test]
    fn the_primary_screen_is_the_origin_output_else_the_top_left_most() {
        let name = |outputs: &[wayland::OutputInfo]| origin_output(outputs).map(|o| o.name.clone());
        let beside = [at("DP-2", 1920, 0), at("DP-1", 0, 0)];
        assert_eq!(name(&beside).as_deref(), Some("DP-1"), "the origin output");
        let moved = [at("HEADLESS-1", 1920, 0)];
        assert_eq!(
            name(&moved).as_deref(),
            Some("HEADLESS-1"),
            "the only output, away from the origin"
        );
        let staggered = [at("DP-1", 0, 200), at("DP-2", 1920, 0), at("DP-3", 3840, 0)];
        assert_eq!(name(&staggered).as_deref(), Some("DP-2"), "the topmost, then the leftmost");
        let left = [at("DP-1", 0, 0), at("DP-2", -1920, 0)];
        assert_eq!(
            name(&left).as_deref(),
            Some("DP-1"),
            "the origin output wins over one further left"
        );
        assert_eq!(name(&[]), None);
    }

    #[test]
    fn persistence_needs_a_ticked_remember_and_caps_at_until_revoked() {
        assert_eq!(granted_persist(2, false), 0);
        assert_eq!(granted_persist(1, false), 0);
        assert_eq!(granted_persist(0, true), 0);
        assert_eq!(granted_persist(1, true), 1);
        assert_eq!(granted_persist(2, true), 2);
        assert_eq!(granted_persist(7, true), 2);
    }

    #[test]
    fn handles_must_lie_below_the_frontends_prefixes() {
        let path = |p| ObjectPath::try_from(p).unwrap();
        let session = path("/org/freedesktop/portal/desktop/session/1_42/t0");
        let request = path("/org/freedesktop/portal/desktop/request/1_42/t0");
        assert!(check_session(&session).is_ok());
        assert!(check_handle(&request, REQUEST_PREFIX).is_ok());
        assert!(check_session(&request).is_err());
        assert!(check_handle(&session, REQUEST_PREFIX).is_err());
        assert!(check_session(&path(PATH)).is_err());
        assert!(check_session(&path("/org/freedesktop/portal/desktop/session")).is_err());
        assert!(check_session(&path("/org/freedesktop/portal/desktop/sessions/x")).is_err());
    }

    #[test]
    fn a_restore_token_restores_only_for_its_app() {
        let target = Target::Output("DP-1".into());
        let token = kept_data("org.example.A", "5e1f", &lastpick::encode(&target));
        let screen = Restore::Remembered(target, "5e1f".into());
        assert_eq!(restored_share(&token, "org.example.A"), Some(screen.clone()));
        assert_eq!(restored_share(&token, "org.example.B"), None);
        assert_eq!(restored_share(&token, ""), None);
        let unbound =
            (RESTORE_VENDOR.to_string(), 2, Variant::from("output:DP-1").try_to_owned().unwrap());
        assert_eq!(restored_share(&unbound, "output"), None, "an older token re-asks");
        let unnamed = restore_data("org.example.A", "output:DP-1");
        assert_eq!(restored_share(&unnamed, "org.example.A"), None);
        let remote = kept_data("org.example.A", "5e1f", "remote-desktop:3;output:DP-1");
        assert_eq!(restored_share(&remote, "org.example.A"), Some(screen));
        let allowed = restore_data("org.example.A", "allowed:5e1f");
        let restore = restored_share(&allowed, "org.example.A");
        assert_eq!(restore, Some(Restore::Allowed("5e1f".into())));
        assert_eq!(format!("{restore:?}"), "Some(allowed)", "no id in the log");
        assert_eq!(restored_share(&allowed, "org.example.B"), None);
    }

    #[test]
    fn a_sender_other_than_the_known_owner_is_checked_against_the_bus_once() {
        use futures_lite::future::block_on;
        let asked = std::cell::Cell::new(0);
        let refresh = |owner: Option<&'static str>| {
            let asked = &asked;
            move || {
                asked.set(asked.get() + 1);
                async move { owner.map(String::from) }
            }
        };
        let (owner, verdict) =
            block_on(check_refreshing(Some(":1.42"), None, refresh(Some(":1.42"))));
        assert!(verdict.is_ok(), "the owner arrived after the cache");
        assert_eq!(owner.as_deref(), Some(":1.42"));
        assert_eq!(asked.get(), 1);
        let (_, verdict) =
            block_on(check_refreshing(Some(":1.42"), Some(":1.42".into()), refresh(None)));
        assert!(verdict.is_ok());
        assert_eq!(asked.get(), 1, "a known owner asks the bus nothing");
        let (owner, verdict) =
            block_on(check_refreshing(Some(":1.7"), Some(":1.42".into()), refresh(Some(":1.42"))));
        assert!(verdict.is_err(), "another peer is still refused");
        assert_eq!(owner.as_deref(), Some(":1.42"));
        assert_eq!(asked.get(), 2);
    }

    #[test]
    fn an_owner_read_off_the_bus_does_not_replace_a_newer_one_the_watch_stored() {
        let f = Frontend::default();
        f.set(Some(":1.50".into()));
        f.replace(&Some(":1.42".into()), Some(":1.43".into()));
        assert_eq!(lock(&f.owner).as_deref(), Some(":1.50"));
        f.replace(&Some(":1.50".into()), Some(":1.51".into()));
        assert_eq!(lock(&f.owner).as_deref(), Some(":1.51"));
    }

    /// Shut until opened: a test seam's blocking step waits on it, so a test holds a call open
    /// between its start and its box.
    pub(crate) struct Gate {
        open: Mutex<bool>,
        opened: std::sync::Condvar,
        reached: AtomicBool,
    }

    impl Gate {
        pub(crate) const fn new() -> Gate {
            Gate {
                open: Mutex::new(false),
                opened: std::sync::Condvar::new(),
                reached: AtomicBool::new(false),
            }
        }

        pub(crate) fn wait(&self) {
            self.reached.store(true, Ordering::SeqCst);
            let mut open = lock(&self.open);
            while !*open {
                open = self.opened.wait(open).unwrap();
            }
        }

        pub(crate) fn open(&self) {
            *lock(&self.open) = true;
            self.opened.notify_all();
        }

        /// Whether a call waits on the gate, within 5 s.
        pub(crate) async fn reached(&self) -> bool {
            for _ in 0..500 {
                if self.reached.load(Ordering::SeqCst) {
                    return true;
                }
                async_io::Timer::after(std::time::Duration::from_millis(10)).await;
            }
            false
        }
    }

    /// `iface` at `PATH` on a portal connection to `bus`, and the client it takes as its
    /// frontend: (client, portal).
    pub(crate) async fn portal_with<I: zbus::object_server::Interface>(
        bus: &crate::lockmode::tests::Bus,
        iface: impl FnOnce(Frontend) -> I,
    ) -> (zbus::Connection, zbus::Connection) {
        let client = reprisebus::testbus::connect(&bus.1).await;
        let frontend = Frontend::default();
        frontend.set(client.unique_name().map(|n| n.to_string()));
        let portal = reprisebus::testbus::connect(&bus.1).await;
        reprisebus::testbus::serve(&portal, PATH, iface(frontend.clone())).await;
        let _ = frontend.conn.set(portal.clone());
        (client, portal)
    }

    /// `method` of `org.freedesktop.impl.portal.<iface>` on `portal`, called by `client`.
    pub(crate) async fn call_portal<B>(
        client: &zbus::Connection,
        portal: &zbus::Connection,
        iface: &str,
        method: &str,
        body: &B,
    ) -> zbus::Result<zbus::Message>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let dest = portal.unique_name().unwrap().to_string();
        let iface = format!("org.freedesktop.impl.portal.{iface}");
        (client.call_method(Some(dest.as_str()), PATH, Some(iface.as_str()), method, body)).await
    }

    /// Close request `handle` on `portal` as the frontend `client` does.
    pub(crate) async fn close_request(
        client: &zbus::Connection,
        portal: &zbus::Connection,
        handle: &str,
    ) -> zbus::Result<zbus::Message> {
        let dest = portal.unique_name().unwrap().to_string();
        let iface = Some("org.freedesktop.impl.portal.Request");
        (client.call_method(Some(dest.as_str()), handle, iface, "Close", &())).await
    }

    pub(crate) async fn request_served(portal: &zbus::Connection, handle: &str) -> bool {
        (portal.object_server().interface::<_, Request>(handle).await).is_ok()
    }

    /// Answers `Check` with what [`Frontend::check`] makes of the caller.
    struct Checked(Frontend);

    #[zbus::interface(name = "org.example.Checked")]
    impl Checked {
        async fn check(
            &self,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
        ) -> zbus::fdo::Result<()> {
            self.0.check(&hdr).await.map(drop)
        }
    }

    #[test]
    fn a_dialog_whose_frontend_or_program_leaves_the_bus_is_cancelled_and_its_request_goes() {
        let bus = crate::lockmode::tests::bus();
        let cancelled_as_one_leaves = async |program: bool| {
            let app = reprisebus::testbus::connect(&bus.1).await;
            let sender = app.unique_name().unwrap()[1..].replace('.', "_");
            let portal = reprisebus::testbus::connect(&bus.1).await;
            let xdp = reprisebus::testbus::connect(&bus.1).await;
            let name = xdp.unique_name().unwrap().to_string();
            let frontend = Frontend::default();
            frontend.set(Some(name.clone()));
            let changes = owner_changes(&portal).await.unwrap();
            let inhibits = inhibit::shared();
            let watch = watch_frontends(
                portal.clone(),
                changes,
                frontend.clone(),
                Sessions::default(),
                inhibits,
            );
            zruntime::spawn(watch).detach();
            let asker = Caller { frontend: frontend.clone(), name };
            let handle = ObjectPath::try_from(format!("{REQUEST_PREFIX}{sender}/t")).unwrap();
            let (gone, _stays) = if program { (app, xdp) } else { (xdp, app) };
            let shown = Arc::new(AtomicBool::new(false));
            let up = shown.clone();
            let dialog = with_request(portal.object_server(), &handle, &asker, None, move |c| {
                up.store(true, Ordering::SeqCst);
                let end = std::time::Instant::now() + reprisebus::testbus::REPLY;
                while !c.load(Ordering::SeqCst) && std::time::Instant::now() < end {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                c.load(Ordering::SeqCst)
            });
            let leave = async {
                while !shown.load(Ordering::SeqCst) {
                    async_io::Timer::after(std::time::Duration::from_millis(5)).await;
                }
                gone.close().await.unwrap();
            };
            let (cancelled, ()) = futures_lite::future::zip(dialog, leave).await;
            assert!(cancelled.unwrap(), "the program leaves: {program}");
            let served = portal.object_server().interface::<_, Request>(&handle).await;
            assert!(served.is_err());
            assert!(lock(&frontend.requests).open.is_empty());
        };
        zbus::block_on(cancelled_as_one_leaves(false));
        zbus::block_on(cancelled_as_one_leaves(true));
    }

    /// Whether the frontend's Close cancels the request `method` of `iface` made, sent while the
    /// box waits for its `x11:` parent; `left` when the program that asked is off the bus by then.
    async fn close_cancels<I, B>(
        bus: &crate::lockmode::tests::Bus,
        (iface, method): (&str, &str),
        serve: impl FnOnce(Frontend, inputlink::Link) -> I,
        body: impl FnOnce(ObjectPath<'static>) -> B,
        left: bool,
    ) -> bool
    where
        I: zbus::object_server::Interface,
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        use crate::inputlink::tests::never_exports;
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let exported = never_exports(theirs);
        let mut served = None;
        let (client, portal) = portal_with(bus, |frontend| {
            served = Some(frontend.clone());
            serve(frontend, link_on(ours))
        })
        .await;
        let frontend = served.unwrap();
        let app = reprisebus::testbus::connect(&bus.1).await;
        let name = app.unique_name().unwrap().to_string();
        let handle = format!("{REQUEST_PREFIX}{}/t", name[1..].replace('.', "_"));
        let body = body(ObjectPath::try_from(handle.clone()).unwrap());
        let answered = async {
            let reply = call_portal(&client, &portal, iface, method, &body).await;
            panic!("{method} answered before its box: {reply:?}")
        };
        let closed = async {
            let wait = std::time::Duration::from_secs(5);
            let asked = blocking::unblock(move || exported.recv_timeout(wait)).await;
            asked.expect("the parent is exported");
            if left {
                app.close().await.unwrap();
                while trusted::pid_of(&client, &name).await.is_some() {}
            }
            close_request(&client, &portal, &handle).await.unwrap();
            let closed = lock(&frontend.requests).open[0].cancel.load(Ordering::SeqCst);
            frontend.cancel_requests_of(client.unique_name().unwrap());
            let gone = lock(&frontend.requests).open[0].cancel.load(Ordering::SeqCst);
            assert!(gone, "a frontend that leaves takes every box with it");
            closed
        };
        futures_lite::future::or(closed, answered).await
    }

    #[test]
    fn only_a_box_that_answers_no_program_stays_when_its_program_leaves() {
        const PARENT: &str = "x11:3a00007";
        const APP: &str = "org.example.App";
        type Options = HashMap<&'static str, Variant<'static>>;
        let bus = crate::lockmode::tests::bus();
        let choose = |choices: &'static [&'static str], left| {
            let options: Options = HashMap::from([
                ("uri", Variant::from("file:///x/a.xyz")),
                ("content_type", Variant::from("application/x-xyz")),
            ]);
            let call = ("AppChooser", "ChooseApplication");
            let body = move |handle| (handle, APP, PARENT, choices, options);
            let serve = appchooser::AppChooser::new;
            zbus::block_on(close_cancels(&bus, call, serve, body, left))
        };
        for choices in [&[][..], &["vim", "gimp"]] {
            assert!(!choose(choices, true), "{choices:?}: the box stays");
            assert!(choose(choices, false), "{choices:?}: the program withdrew");
        }
        for left in [true, false] {
            let serve = |frontend, link| access::Access { frontend, link };
            let body = |handle| (handle, APP, PARENT, "Title", "", "", Options::new());
            let call = ("Access", "AccessDialog");
            assert!(zbus::block_on(close_cancels(&bus, call, serve, body, left)));
            let serve = |frontend, link| filechooser::FileChooser { frontend, link };
            let body = |handle| (handle, APP, PARENT, "Title", Options::new());
            let call = ("FileChooser", "OpenFile");
            assert!(zbus::block_on(close_cancels(&bus, call, serve, body, left)));
            let serve = |frontend, link| dynamiclauncher::DynamicLauncher { frontend, link };
            let body = |handle| (handle, APP, PARENT, "Maps", Variant::from("x"), Options::new());
            let call = ("DynamicLauncher", "PrepareInstall");
            assert!(zbus::block_on(close_cancels(&bus, call, serve, body, left)));
        }
    }

    #[test]
    fn a_program_gone_before_its_box_opens_has_left_it_or_closed_it() {
        let bus = crate::lockmode::tests::bus();
        zbus::block_on(async {
            let (client, portal) = portal_with(&bus, Checked).await;
            let interface = portal.object_server().interface::<_, Checked>(PATH).await;
            let asker = Caller {
                frontend: interface.unwrap().get().await.0.clone(),
                name: client.unique_name().unwrap().to_string(),
            };
            let app = reprisebus::testbus::connect(&bus.1).await;
            let name = app.unique_name().unwrap().to_string();
            let left = async |token: &str, app_id: &str, on_leave: OnLeave| {
                let handle = format!("{REQUEST_PREFIX}{}/{token}", name[1..].replace('.', "_"));
                let handle = ObjectPath::try_from(handle).unwrap();
                let server = portal.object_server();
                let served = Served::serve(
                    REQUEST_PREFIX,
                    server,
                    &handle,
                    &asker,
                    app_id,
                    on_leave,
                    &[],
                    true,
                );
                let served = served.await.unwrap();
                let closed = served.closed();
                let left = lock(&asker.frontend.requests).open[0].left || closed;
                let (from, unnamed) = (served.asker.clone(), served.unnamed);
                served.end().await;
                assert_eq!(from.app_id.unwrap_or_default(), app_id);
                assert_eq!(from.pid, (!left).then(std::process::id));
                assert_eq!(unnamed, from.pid.filter(|_| app_id.is_empty()));
                assert_eq!(closed, left && on_leave == OnLeave::Close);
                left
            };
            for on_leave in [OnLeave::Stay, OnLeave::Close] {
                assert!(!left("there", "org.example.App", on_leave).await);
                assert!(!left("nameless", "", on_leave).await);
            }
            app.close().await.unwrap();
            while trusted::pid_of(&client, &name).await.is_some() {}
            for on_leave in [OnLeave::Stay, OnLeave::Close] {
                assert!(left("gone", "org.example.App", on_leave).await, "{on_leave:?}");
            }
        });
    }

    #[test]
    fn an_app_leaves_one_box_behind_the_one_asked_last() {
        let frontend = Frontend::default();
        frontend.set(Some(":1.5".into()));
        let asker = Caller { frontend: frontend.clone(), name: ":1.5".into() };
        let ask = |app: &str| {
            let cancel = Arc::new(AtomicBool::new(false));
            let held = asker.hold(&cancel, app, true, &[], true).unwrap();
            (cancel, held)
        };
        let closed = |b: &(Arc<AtomicBool>, Held)| b.0.load(Ordering::SeqCst);
        let other = ask("org.example.Other");
        frontend.leave(&other.0);
        for (app, in_order) in [("org.example.App", true), ("org.example.App", false), ("", true)] {
            let (first, second) = (ask(app), ask(app));
            let (one, two) = if in_order { (&first, &second) } else { (&second, &first) };
            frontend.leave(&one.0);
            assert!(!closed(&first) && !closed(&second), "one left, one asked");
            frontend.leave(&two.0);
            assert!(closed(&first), "the older closes, left first: {in_order}");
            frontend.leave(&first.0);
            frontend.cancel_requests_of(":1.7");
            assert!(!closed(&second) && !closed(&other), "the newer stays");
        }
        let third = ask("org.example.App");
        frontend.leave(&third.0);
        frontend.cancel_requests_of(":1.5");
        assert!(closed(&third) && closed(&other), "the frontend left");
    }

    #[test]
    fn a_box_an_app_left_takes_none_of_its_two_requests() {
        let frontend = Frontend::default();
        frontend.set(Some(":1.5".into()));
        let asker = Caller { frontend: frontend.clone(), name: ":1.5".into() };
        let left = Arc::new(AtomicBool::new(false));
        let hold =
            |cancel: &Arc<AtomicBool>| asker.hold(cancel, "org.example.App", true, &[], true);
        let _box = hold(&left).unwrap();
        frontend.leave(&left);
        let _first = hold(&Arc::default()).unwrap();
        let _second = hold(&Arc::default()).expect("the box left is not one of the two");
        assert!(hold(&Arc::default()).is_err());
    }

    #[test]
    fn a_dialog_for_a_frontend_that_left_before_it_opened_is_cancelled_at_once() {
        let frontend = Frontend::default();
        frontend.set(Some(":1.9".into()));
        let asker = Caller { frontend: frontend.clone(), name: ":1.5".into() };
        let cancel = Arc::new(AtomicBool::new(false));
        let held = asker.hold(&cancel, "org.example.App", true, &[], true).unwrap();
        assert!(cancel.load(Ordering::SeqCst));
        drop(held);
        assert!(lock(&frontend.requests).open.is_empty());
    }

    #[test]
    fn requests_past_an_app_s_two_or_eight_in_all_are_refused_until_one_ends() {
        let frontend = Frontend::default();
        frontend.set(Some(":1.5".into()));
        let asker = Caller { frontend, name: ":1.5".into() };
        let hold = |app: &str| asker.hold(&Arc::new(AtomicBool::new(false)), app, true, &[], true);
        let first = hold("org.example.Flood").unwrap();
        let _second = hold("org.example.Flood").unwrap();
        assert!(matches!(hold("org.example.Flood"), Err(zbus::fdo::Error::LimitsExceeded(_))));
        drop(first);
        let third = hold("org.example.Flood").expect("a slot came free");
        let no_id: Vec<_> = (0..REQUESTS - 2).map(|_| hold("").unwrap()).collect();
        assert!(hold("org.example.Other").is_err(), "all eight are open");
        let start = || {
            let cancel = Arc::new(AtomicBool::new(false));
            asker.hold(&cancel, "org.example.Flood", true, &[], false)
        };
        let starts: Vec<_> = (0..UNBOXED_PER_APP).map(|_| start().unwrap()).collect();
        assert!(start().is_err());
        drop(no_id);
        assert!(hold("org.example.Other").is_ok());
        let mut waits: Vec<_> = starts.iter().take(2).map(|s| Box::pin(s.opens_box())).collect();
        let mut opens = |i: usize| zbus::block_on(futures_lite::future::poll_once(&mut waits[i]));
        assert_eq!([opens(1), opens(0)], [None, None]);
        drop(third);
        assert_eq!([opens(1), opens(0)], [None, Some(true)], "the one that came first");
    }

    #[test]
    fn a_sandboxed_app_closed_or_refused_too_often_waits_and_no_other_app_does() {
        for (ending, most, wait) in [(Ending::Closed, 3, 10), (Ending::Refused, 5, 60)] {
            let frontend = Frontend::default();
            frontend.set(Some(":1.5".into()));
            let asker = Caller { frontend, name: ":1.5".into() };
            let now = Instant::now();
            let open = |app: &str, sandboxed: bool, endings: &[Ending], at: Instant| {
                let cancel = Arc::new(AtomicBool::new(false));
                asker.hold_at(&cancel, app, sandboxed, endings, true, at)
            };
            let end = |app: &str, sandboxed: bool| {
                let held = open(app, sandboxed, Ending::BOTH, now)?;
                match ending {
                    Ending::Closed => held.cancel.store(true, Ordering::SeqCst),
                    Ending::Refused => held.refused.store(true, Ordering::SeqCst),
                }
                zbus::fdo::Result::Ok(())
            };
            for _ in 0..most {
                end("org.example.Churn", true).expect("not held off yet");
            }
            let held_off = end("org.example.Churn", true);
            assert!(matches!(held_off, Err(zbus::fdo::Error::LimitsExceeded(_))), "{ending:?}");
            let chooser = open("org.example.Churn", true, &[Ending::Closed], now);
            assert_eq!(chooser.is_ok(), ending == Ending::Refused, "the file dialog");
            end("org.example.Churn", false).expect("a host program with the id");
            for _ in 0..=most {
                end("org.example.Shared", false).expect("a host program never waits");
                drop(open("org.example.Calm", true, Ending::BOTH, now).expect("allowed each time"));
            }
            end("org.example.Shared", true).expect("the host program's ends are not the app's");
            let soon = Instant::now() + Duration::from_secs(wait - 1);
            assert!(open("org.example.Churn", true, Ending::BOTH, soon).is_err(), "{ending:?}");
            let later = Instant::now() + Duration::from_secs(wait);
            assert!(open("org.example.Churn", true, Ending::BOTH, later).is_ok(), "{ending:?}");
        }
    }

    #[test]
    fn each_hold_off_soon_after_the_last_waits_twice_as_long_up_to_five_minutes() {
        let t = Instant::now();
        let mut l = Ledger::default();
        let closed = Ending::Closed;
        let churn = |l: &mut Ledger, at: Instant| {
            for _ in 0..closed.limit().0 {
                l.ended.push(("c".into(), closed, at));
            }
            assert!(l.held_off("c", closed, at));
        };
        let wait = |l: &Ledger| l.held_off[&("c".to_string(), closed)].1;
        churn(&mut l, t);
        let s = Duration::from_secs;
        assert!(l.held_off("c", closed, t + s(9)));
        assert!(!l.held_off("c", closed, t + s(10)));
        churn(&mut l, t + s(15));
        assert!(l.held_off("c", closed, t + s(34)), "twenty seconds this time");
        assert!(!l.held_off("c", closed, t + s(35)));
        let mut at = t + s(40);
        for _ in 0..8 {
            churn(&mut l, at);
            at += wait(&l);
        }
        assert_eq!(wait(&l), HOLD_OFF_MAX);
        let quiet = at + QUIET;
        churn(&mut l, quiet);
        assert_eq!(wait(&l), s(10), "a quiet minute starts it over");
    }

    #[test]
    fn closing_a_session_cancels_every_dialog_it_has_up() {
        let bus = crate::lockmode::tests::bus();
        zbus::block_on(async {
            let portal = reprisebus::testbus::connect(&bus.1).await;
            let frontend = Frontend::default();
            frontend.set(Some(":1.5".into()));
            let asker = Caller { frontend, name: ":1.5".into() };
            let key = format!("{SESSION_PREFIX}1_1/s");
            let sessions: Sessions = Arc::default();
            let session =
                SessionData::new(":1.5".into(), SessionKind::ScreenCast(Default::default()));
            sessions.lock().unwrap().insert(key.clone(), session);
            let up = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let asker = &asker;
            let dialog = |n: u32| {
                let handle = ObjectPath::try_from(format!("{REQUEST_PREFIX}1_1/t{n}")).unwrap();
                let (up, server, sessions, key) =
                    (up.clone(), portal.object_server(), &sessions, &key);
                async move {
                    with_request(server, &handle, asker, Some((sessions, key)), move |c| {
                        up.fetch_add(1, Ordering::SeqCst);
                        let end = std::time::Instant::now() + reprisebus::testbus::REPLY;
                        while !c.load(Ordering::SeqCst) && std::time::Instant::now() < end {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        c.load(Ordering::SeqCst)
                    })
                    .await
                    .unwrap()
                }
            };
            let close = async {
                while up.load(Ordering::SeqCst) < 2 {
                    async_io::Timer::after(std::time::Duration::from_millis(5)).await;
                }
                let data = sessions.lock().unwrap().remove(&key);
                end_session(&portal, &key, data).await;
            };
            let both = futures_lite::future::zip(dialog(1), dialog(2));
            let ((first, second), ()) = futures_lite::future::zip(both, close).await;
            assert!(first && second);
        });
    }

    #[test]
    fn a_session_stored_after_its_frontend_left_ends_with_the_rest_of_its_sessions() {
        let bus = crate::lockmode::tests::bus();
        zbus::block_on(async {
            let conn = reprisebus::testbus::connect(&bus.1).await;
            let sessions: Sessions = Arc::default();
            let kind = || SessionKind::ScreenCast(CastState::default());
            let key = |n: u32| format!("{SESSION_PREFIX}1_1/s{n}");
            sessions.lock().unwrap().insert(key(1), SessionData::new(":1.5".into(), kind()));
            let frontend = Frontend::default();
            frontend.set(Some(":1.9".into()));
            let open = async |n, owner| {
                let call = zbus::Message::method_call(PATH, "CreateSession").sender(owner);
                let call = call.build(&()).unwrap();
                let handle = ObjectPath::try_from(key(n)).unwrap();
                frontend.open_session(&conn, &sessions, &call.header(), &handle, kind()).await
            };
            assert_eq!(open(3, ":1.9").await.unwrap(), RESPONSE_OK);
            assert_eq!(sessions.lock().unwrap().len(), 2);
            assert_eq!(open(2, ":1.5").await.unwrap(), RESPONSE_OTHER);
            let left: Vec<String> = sessions.lock().unwrap().keys().cloned().collect();
            assert_eq!(left, [key(3)], "only the live frontend's session stays");
        });
    }

    #[test]
    fn the_screencast_version_is_the_newest_its_stream_keys_need() {
        let props = StreamProps {
            position: Some((0, 0)),
            size: (640, 480),
            source_type: SOURCE_MONITOR,
            mapping_id: Some("m".into()),
            pipewire_serial: 9,
        };
        use zbus::wire::{LE, serialized::Context, to_bytes};
        let data = to_bytes(Context::new(LE, 0), &props).unwrap();
        let (dict, _): (HashMap<String, OwnedVariant>, _) = data.deserialize().unwrap();
        let since = [("mapping_id", 5), ("pipewire-serial", 6)];
        let newest = (since.iter()).filter(|(k, _)| dict.contains_key(*k)).map(|(_, v)| *v).max();
        assert_eq!(newest, Some(SCREENCAST_VERSION));
    }

    /// Whether a caller owning `FRONTEND` passes [`Frontend::check`] when its process is read from
    /// `proc` (`/proc` when None).
    fn frontend_passes(proc: Option<&std::path::Path>) -> bool {
        let bus = crate::lockmode::tests::bus();
        zbus::block_on(async {
            let caller = reprisebus::testbus::connect(&bus.1).await;
            caller.request_name(FRONTEND).await.unwrap();
            let identities =
                proc.map_or_else(Default::default, reprisebus::peer::Identities::under);
            let frontend = Frontend { identities: Arc::new(identities), ..Frontend::default() };
            frontend.set(caller.unique_name().map(|n| n.to_string()));
            let portal = reprisebus::testbus::connect(&bus.1).await;
            reprisebus::testbus::serve(&portal, PATH, Checked(frontend.clone())).await;
            let _ = frontend.conn.set(portal.clone());
            let dest = portal.unique_name().unwrap().to_string();
            let call = caller.call_method(
                Some(dest.as_str()),
                PATH,
                Some("org.example.Checked"),
                "Check",
                &(),
            );
            call.await.is_ok()
        })
    }

    #[test]
    fn a_sandboxed_app_owning_the_frontends_name_may_not_call() {
        assert!(frontend_passes(None), "xdg-desktop-portal runs outside a sandbox");
        let proc = tempfile::tempdir().unwrap();
        let root = proc.path().join(std::process::id().to_string()).join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(".flatpak-info"), "[Application]\nname=org.example.Squat\n")
            .unwrap();
        std::fs::write(root.with_file_name("stat"), "42 (squat) S 1 42\n").unwrap();
        assert!(!frontend_passes(Some(proc.path())));
    }

    #[test]
    fn only_the_frontends_unique_name_may_call() {
        assert!(check_frontend(Some(":1.42"), Some(":1.42")).is_ok());
        for (sender, owner) in
            [(Some(":1.43"), Some(":1.42")), (Some(":1.42"), None), (None, Some(":1.42"))]
        {
            assert!(matches!(
                check_frontend(sender, owner),
                Err(zbus::fdo::Error::AccessDenied(_))
            ));
        }
    }

    #[test]
    fn reprise_portal_lists_every_portal_interface_the_crate_defines() {
        const PREFIX: &str = "#[zbus::interface(name = \"org.freedesktop.impl.portal.";
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut defined = std::collections::BTreeSet::new();
        for f in std::fs::read_dir(src).unwrap().flatten() {
            let text = std::fs::read_to_string(f.path()).unwrap();
            for line in text.lines() {
                if let Some(rest) = line.trim().strip_prefix(PREFIX)
                    && let Some((name, _)) = rest.split_once('"')
                    // PermissionStore is xdg-desktop-portal's, served here only by a test fake.
                    && !["Request", "Session", "PermissionStore"].contains(&name)
                {
                    defined.insert(format!("org.freedesktop.impl.portal.{name}"));
                }
            }
        }
        assert_eq!(std::collections::BTreeSet::from_iter(listed().map(String::from)), defined);
    }

    /// The interfaces xdg-desktop-portal calls.
    fn listed() -> impl Iterator<Item = &'static str> {
        let file = include_str!("../../../data/portal/reprise.portal");
        let line = file.lines().find_map(|l| l.strip_prefix("Interfaces="));
        line.expect("an Interfaces= line").split(';').filter(|s| !s.is_empty())
    }

    /// The plainest value of a type.
    fn blank(of: &zbus::Signature) -> Variant<'static> {
        use zbus::Signature;
        match of {
            Signature::Str => "".into(),
            Signature::ObjectPath => ObjectPath::from_static_str_unchecked("/").into(),
            Signature::Bool => false.into(),
            Signature::I32 => 0i32.into(),
            Signature::U32 => 0u32.into(),
            Signature::F64 => 0f64.into(),
            Signature::Variant => Variant::Variant(Box::new(0u32.into())),
            Signature::Array(items) => zbus::Array::new(items).into(),
            Signature::Dict { key, value } => zbus::Dict::new(key, value).into(),
            other => panic!("no blank {other}"),
        }
    }

    #[test]
    fn a_program_that_is_not_the_frontend_gets_no_method_of_any_portal() {
        let bus = crate::lockmode::tests::bus();
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            inputlink::tests::fake_compositor(&mut theirs, 2, 15);
            while inputlink::tests::request(&mut theirs).is_ok() {}
        });
        zbus::block_on(async {
            let link = link_on(ours);
            let forget = grants::Forget {
                grants: grants::Grants::kept().0,
                sessions: Sessions::default(),
                stops: link.stops().clone(),
                host_only: Default::default(),
            };
            let frontend = Frontend::default();
            let xdp = reprisebus::testbus::service(&bus.1, FRONTEND, |b| b).await;
            frontend.set(xdp.unique_name().map(|n| n.to_string()));
            let address = zbus::connection::Builder::address(bus.1.as_str());
            let (notes, notices) = Default::default();
            let portal =
                serve(address, link, notes, notices, inhibit::shared(), forget, &frontend).await;
            let portal = portal.unwrap();
            let _ = frontend.conn.set(portal.clone());
            let stranger = reprisebus::testbus::connect(&bus.1).await;
            let refused = async |from, iface: &str, method: &str, types: Vec<&str>| {
                let body = (types.iter()).fold(zbus::Structure::builder(), |body, t| {
                    body.append_field(blank(&(*t).try_into().unwrap()))
                });
                let iface = iface.rsplit('.').next().unwrap();
                let reply = match body.build() {
                    Ok(body) => call_portal(from, &portal, iface, method, &body).await,
                    Err(_) => call_portal(from, &portal, iface, method, &()).await,
                };
                matches!(reply, Err(zbus::Error::FDO(e))
                    if matches!(*e, zbus::fdo::Error::AccessDenied(_)))
            };

            let to = portal.unique_name().unwrap().to_owned();
            let seen = zbus::fdo::IntrospectableProxy::builder(&stranger).destination(to);
            let seen = seen.path(PATH).build().await.unwrap().introspect().await.unwrap();
            let mut let_in = Vec::new();
            for iface in listed() {
                let (_, rest) = seen.split_once(&format!("<interface name=\"{iface}\">")).unwrap();
                let (methods, _) = rest.split_once("</interface>").unwrap();
                let methods: Vec<&str> = methods.split("<method name=\"").skip(1).collect();
                assert!(!methods.is_empty(), "{iface}");
                for m in methods {
                    let (name, args) = m.split_once('"').unwrap();
                    let args = args.split("</method>").next().unwrap().lines();
                    let types = args
                        .filter(|l| l.contains("direction=\"in\""))
                        .map(|l| l.split("type=\"").nth(1).unwrap().split('"').next().unwrap());
                    if !refused(&stranger, iface, name, types.collect()).await {
                        let_in.push(format!("{iface}.{name}"));
                    }
                }
            }
            assert_eq!(let_in, Vec::<String>::new());
            let own = refused(&xdp, "Notification", "RemoveNotification", vec!["s", "s"]);
            assert!(!own.await, "the frontend's own call");
        });
    }

    #[test]
    fn a_frontend_leaving_takes_only_its_own_sessions() {
        let mut map = HashMap::new();
        for (key, owner) in [("a", ":1.5"), ("b", ":1.9"), ("c", ":1.5")] {
            let kind = SessionKind::ScreenCast(CastState::default());
            let data = SessionData::new(owner.into(), kind);
            map.insert(key.to_string(), data);
        }
        let mut gone: Vec<String> =
            take_owned_by(&mut map, ":1.5").into_iter().map(|(k, _)| k).collect();
        gone.sort();
        assert_eq!(gone, ["a", "c"]);
        assert_eq!(map.keys().collect::<Vec<_>>(), ["b"]);
        assert!(take_owned_by(&mut map, ":1.7").is_empty());
    }

    fn denied(
        _: permit::Kind,
        _: &str,
        _: Vec<String>,
        _: bool,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> permit::Answer {
        permit::Answer::Deny
    }

    #[test]
    fn a_no_to_each_portals_box_counts_for_the_app_that_asked() {
        // A box that is a child process is the test program here, which ends without an answer.
        let bus = lockmode::tests::bus();
        zbus::block_on(async {
            let mut shared = None;
            let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            std::thread::spawn(move || {
                use inputlink::tests::{answer_sync, fake_compositor, request, send};
                const PICK_COLOR: u32 = 6;
                let input = fake_compositor(&mut theirs, 2, 15);
                while let Ok((object, opcode, body)) = request(&mut theirs) {
                    if (object, opcode) == (input, PICK_COLOR) {
                        let pick = u32::from_ne_bytes(body[..4].try_into().unwrap());
                        send(&mut theirs, pick, 1, &[]);
                    } else {
                        answer_sync(&mut theirs, object, opcode, &body);
                    }
                }
            });
            let link = inputlink::tests::link_on(ours);
            let (client, portal) = portal_with(&bus, |frontend| {
                shared = Some(frontend.clone());
                access::Access { frontend, link: link.clone() }
            })
            .await;
            let frontend = || shared.clone().unwrap();
            let sessions = Sessions::default();
            use reprisebus::testbus;
            let shots = screenshot::Screenshot {
                frontend: frontend(),
                link: link.clone(),
                ask: denied,
                lock: inhibit::shared(),
            };
            testbus::serve(&portal, PATH, shots).await;
            let account = account::Account {
                frontend: frontend(),
                link: link.clone(),
                whoami: || Some(account::tests::jane(None)),
            };
            testbus::serve(&portal, PATH, account).await;
            let launchers =
                dynamiclauncher::DynamicLauncher { frontend: frontend(), link: link.clone() };
            testbus::serve(&portal, PATH, launchers).await;
            let usb = usb::Usb {
                frontend: frontend(),
                link: link.clone(),
                ask: |_, _| false,
                stored: |_, _| Ok(None),
            };
            testbus::serve(&portal, PATH, usb).await;
            let wallpaper = wallpaper::Wallpaper {
                frontend: frontend(),
                link: link.clone(),
                read: |_| Some((tempfile::tempfile().unwrap(), "/tmp/a.png".into())),
                open: Default::default(),
            };
            testbus::serve(&portal, PATH, wallpaper).await;
            let capture = inputcapture::InputCapture {
                sessions: sessions.clone(),
                link: link.clone(),
                frontend: frontend(),
                stored: |_, _| Ok(None),
            };
            testbus::serve(&portal, PATH, capture).await;
            let shortcuts = globalshortcuts::GlobalShortcuts {
                sessions,
                link: link.clone(),
                frontend: frontend(),
                config: || Ok(toml_edit::DocumentMut::new()),
                balloons: Default::default(),
                starts: Default::default(),
            };
            testbus::serve(&portal, PATH, shortcuts).await;
            let chooser = filechooser::FileChooser { frontend: frontend(), link: link.clone() };
            testbus::serve(&portal, PATH, chooser).await;

            let at = |prefix: &str| ObjectPath::try_from(format!("{prefix}app/no")).unwrap();
            let (handle, session) = (&at(REQUEST_PREFIX), &at(SESSION_PREFIX));
            let app = "org.example.Nag";
            let none: &HashMap<&str, Variant<'_>> = &HashMap::new();
            let counted = || {
                let ended = std::mem::take(&mut lock(&frontend().requests).ended);
                ended.into_iter().map(|(app, ending, _)| (app, ending)).collect::<Vec<_>>()
            };
            macro_rules! says_no {
                ($iface:literal, $method:literal, $body:expr, $counts:expr) => {
                    let _ = call_portal(&client, &portal, $iface, $method, &$body).await;
                    let want = $counts.then(|| (app.to_string(), Ending::Refused));
                    assert_eq!(counted(), Vec::from_iter(want), "{}", $method);
                };
            }
            says_no!("Access", "AccessDialog", (handle, app, "", "t", "s", "b", none), true);
            says_no!("Account", "GetUserInformation", (handle, app, "", none), true);
            says_no!("Screenshot", "Screenshot", (handle, app, "", none), true);
            says_no!("Screenshot", "PickColor", (handle, app, "", none), true);
            let icon = Variant::from("");
            let install = (handle, app, "", "Web", icon, none);
            says_no!("DynamicLauncher", "PrepareInstall", install, true);
            let device = vec![("dev1", none, none)];
            says_no!("Usb", "AcquireDevices", (handle, "", app, device, none), true);
            let uri = "file:///tmp/a.png";
            says_no!("Wallpaper", "SetWallpaperURI", (handle, app, "", uri, none), true);
            let both = HashMap::from([("capabilities", Variant::U32(3))]);
            let create = (handle, session, app, "", both);
            says_no!("InputCapture", "CreateSession", create, true);
            says_no!("GlobalShortcuts", "CreateSession", (handle, session, app, none), false);
            let talk = vec![("talk", HashMap::from([("description", Variant::from("Talk"))]))];
            let bind = (handle, session, talk, "", none);
            says_no!("GlobalShortcuts", "BindShortcuts", bind, true);
            let open = (handle, app, "", "Open", none);
            says_no!("FileChooser", "OpenFile", open, false);

            let access = (handle, app, "", "t", "s", "b", none);
            let ask = || call_portal(&client, &portal, "Access", "AccessDialog", &access);
            for _ in 0..5 {
                assert!(!ask().await.unwrap_err().to_string().contains("LimitsExceeded"));
            }
            assert!(ask().await.unwrap_err().to_string().contains("LimitsExceeded"));
            let chooser = call_portal(&client, &portal, "FileChooser", "OpenFile", &open).await;
            chooser.expect("the file dialog opens while the app waits");
        });
    }
}
