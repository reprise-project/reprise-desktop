//! `org.freedesktop.impl.portal.Inhibit`: an app keeping the screen awake or the machine from
//! sleeping until it closes the call's `Request`.
//!
//! Idle shares one `org.freedesktop.ScreenSaver` cookie, taken for the first inhibition and given
//! back after the last; Suspend holds a logind `sleep` block descriptor; Logout goes into the list
//! `org.reprise.SessionEnd` gives the compositor, with the app's process. A call that cannot hold
//! what it asked for fails and holds nothing.

use crate::shares;
use reprisebus::desklock::RETRY;
use reprisebus::peer::Placement;
use std::collections::{HashMap, HashSet};
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use zbus::object_server::SignalEmitter;
use zbus::{ObjectPath, OwnedObjectPath, Variant};

pub const FLAG_LOGOUT: u32 = 1;
pub const FLAG_SWITCH: u32 = 2;
pub const FLAG_SUSPEND: u32 = 4;
pub const FLAG_IDLE: u32 = 8;

const SCREENSAVER: &str = "org.freedesktop.ScreenSaver";
const SCREENSAVER_PATH: &str = "/org/freedesktop/ScreenSaver";
const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";
const LOGIND_SESSION: &str = "org.freedesktop.login1.Session";
const NO_SESSION: &str = "org.freedesktop.login1.NoSessionForPID";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const SESSION_RUNNING: u32 = 1;
const SESSION_QUERY_END: u32 = 2;
const SESSION_ENDING: u32 = 3;
/// So the frontend has the monitor session in hand before its first `StateChanged` comes.
const FIRST_STATE_DELAY: std::time::Duration = std::time::Duration::from_millis(100);
const REASON_CHARS: usize = 63;
/// The most logout holds of one app (one process, for an app with no app id) a session end is
/// told of.
const LOGOUT_PER_APP: usize = 8;
/// How long a session end waits for the monitors to answer query-end: the spec gives an app 1 s
/// to call `QueryEndResponse`, after holding off log off if it will.
const QUERY_END_ANSWER: std::time::Duration = std::time::Duration::from_secs(1);
/// How long after the portal or its frontend gets a new owner ([`Inhibits::restarted`]) a session
/// end's query waits before it moves the monitors: programs that monitored a portal before a
/// restart make their monitors again once the name has a new owner. With [`QUERY_END_ANSWER`] it
/// stays under the compositor's 2 s call timeout.
const MONITORS_BACK: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Default)]
struct Held {
    owner: String,
    idle: bool,
    sleep: Option<OwnedFd>,
    /// App id, reason and the app's pid (0 when the bus can't say).
    logout: Option<(String, String, u32)>,
}

/// A message to the idle task, which owns the cookie.
pub enum IdleMsg {
    /// One more idle inhibition, for `app` because of `reason`; the reply says whether idle is
    /// held.
    Take {
        app: String,
        reason: String,
        reply: async_channel::Sender<bool>,
    },
    Release,
}

/// The open inhibitions by request handle, the monitor sessions by path with their frontend, the
/// way to the idle task, what the desktop's lock reads from and who is ending the session.
pub struct Inhibits {
    held: Mutex<HashMap<String, Held>>,
    monitors: Mutex<HashMap<String, String>>,
    /// The monitors told of query-end that have not answered it yet, and the wake for each answer.
    unanswered: Mutex<HashSet<String>>,
    answers: (async_channel::Sender<()>, async_channel::Receiver<()>),
    idle: async_channel::Sender<IdleMsg>,
    lock: Mutex<LockSources>,
    /// The unique name whose `SessionEnd.Query(true)` or `Closing` moved the monitors off running.
    ender: Mutex<Option<Ender>>,
    /// When the portal or its frontend last got a new owner.
    restarted: Mutex<std::time::Instant>,
    /// The frontend's owner as last heard ([`Inhibits::frontend_owner`]).
    frontend: Mutex<Option<String>>,
    /// [`MONITORS_BACK`] outside tests.
    monitors_back: std::time::Duration,
    /// [`QUERY_END_ANSWER`] outside tests.
    query_end_answer: std::time::Duration,
    /// The shares programs may go on with, which a lock ends.
    pub(crate) shares: shares::Shares,
}

/// Who is ending the session, and how far it came.
#[derive(Clone, Debug, PartialEq)]
struct Ender {
    name: String,
    phase: Phase,
}

/// A session end's step, which the monitors' `session-state` follows: asking the programs, then
/// closing them. An ender's phase only moves forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    QueryEnd,
    Ending,
}

/// The compositor's lock once its owner is verified, else logind's `LockedHint` for the
/// compositor's session; locked while neither is known.
#[derive(Default)]
struct LockSources {
    desktop: Option<bool>,
    hint: Option<bool>,
}

impl LockSources {
    fn locked(&self) -> bool {
        self.desktop.or(self.hint).unwrap_or(true)
    }

    fn known_locked(&self) -> bool {
        self.desktop.or(self.hint) == Some(true)
    }
}

pub type Shared = Arc<Inhibits>;

/// The shared state, and the receiving end `run_idle` takes.
pub fn shared() -> (Shared, async_channel::Receiver<IdleMsg>) {
    let (tx, rx) = async_channel::unbounded();
    let shared = Inhibits {
        held: Mutex::default(),
        monitors: Mutex::default(),
        unanswered: Mutex::default(),
        answers: async_channel::bounded(1),
        idle: tx,
        lock: Mutex::default(),
        ender: Mutex::default(),
        restarted: Mutex::new(std::time::Instant::now()),
        frontend: Mutex::default(),
        monitors_back: MONITORS_BACK,
        query_end_answer: QUERY_END_ANSWER,
        shares: Default::default(),
    };
    (Arc::new(shared), rx)
}

impl Inhibits {
    async fn take_idle(&self, app: &str, reason: &str) -> bool {
        let (reply, answer) = async_channel::bounded(1);
        let msg = IdleMsg::Take {
            app: app.to_string(),
            reason: reason.to_string(),
            reply,
        };
        self.idle.send(msg).await.is_ok() && answer.recv().await.unwrap_or(false)
    }

    fn release(&self, held: Held) {
        if held.idle {
            let _ = self.idle.try_send(IdleMsg::Release);
        }
        drop(held.sleep);
    }

    fn logout_holders(&self) -> Vec<(String, String, u32)> {
        let held = self.held.lock().unwrap();
        let mut v: Vec<(&String, &(String, String, u32))> = held
            .iter()
            .filter_map(|(k, h)| Some((k, h.logout.as_ref()?)))
            .collect();
        v.sort_by(|a, b| a.0.cmp(b.0));
        let mut per_app: HashMap<(&str, u32), usize> = HashMap::new();
        (v.into_iter())
            .filter(|(_, (app, _, pid))| {
                // A sandboxed app counts once over all its processes; host apps have no app id.
                let pid = if app.is_empty() { *pid } else { 0 };
                let n = per_app.entry((app.as_str(), pid)).or_default();
                *n += 1;
                *n <= LOGOUT_PER_APP
            })
            .map(|(_, l)| l.clone())
            .collect()
    }

    /// Whether a source says the desktop is locked; false while neither has answered, where a
    /// monitor reads locked.
    pub fn known_locked(&self) -> bool {
        self.lock.lock().unwrap().known_locked()
    }

    /// Whether the desktop is locked, or may be while no source has answered.
    pub fn locked(&self) -> bool {
        self.lock.lock().unwrap().locked()
    }

    /// [`shares::Shares::allow`], refused while [`Inhibits::locked`].
    pub fn allow_share(&self, to: shares::Asker, picture: shares::Picture) -> Option<shares::Held> {
        let held = self.shares.allow(to, picture)?;
        // Read after the share is in: a lock from here on ends it, one before is seen here.
        if self.locked() {
            held.end();
            return None;
        }
        Some(held)
    }

    /// [`shares::Shares::claim`], refused while [`Inhibits::locked`].
    pub fn claim_share(
        &self,
        id: &str,
        by: &shares::Asker,
        cursor_mode: u32,
    ) -> Option<shares::Held> {
        if self.locked() {
            return None;
        }
        self.shares.claim(id, by, cursor_mode)
    }

    #[cfg(test)]
    pub(crate) fn set_desktop_locked(&self, locked: bool) {
        self.change_lock(|s| s.desktop = Some(locked));
    }

    /// The monitors still owing a query-end answer.
    fn owing(&self) -> usize {
        let monitors = self.monitors.lock().unwrap();
        let unanswered = self.unanswered.lock().unwrap();
        unanswered
            .iter()
            .filter(|p| monitors.contains_key(*p))
            .count()
    }

    /// The portal took its bus name, or its frontend has a new owner: the programs make their
    /// monitors again from now.
    pub fn restarted(&self) {
        *self.restarted.lock().unwrap() = std::time::Instant::now();
    }

    /// The frontend's owner is `owner`, from its NameOwnerChanged or read off the bus: a new one
    /// counts as a restart ([`Inhibits::restarted`]).
    pub fn frontend_owner(&self, owner: Option<&str>) {
        let mut heard = self.frontend.lock().unwrap();
        if owner.is_some() && heard.as_deref() != owner {
            self.restarted();
        }
        *heard = owner.map(String::from);
    }

    /// Wait until [`MONITORS_BACK`] after the last restart, so the monitors it lost are back.
    async fn monitors_back(&self) {
        let at = *self.restarted.lock().unwrap() + self.monitors_back;
        if std::time::Instant::now() < at {
            log::info!("Inhibit monitor: a session end waits for the monitors after a restart");
            async_io::Timer::at(at).await;
        }
    }

    /// Wait until every monitor told of query-end answered, or `deadline` passed.
    async fn answered(&self, deadline: std::time::Instant) {
        loop {
            let owing = self.owing();
            if owing == 0 {
                return;
            }
            let woke =
                futures_lite::future::or(async { self.answers.1.recv().await.ok() }, async {
                    async_io::Timer::at(deadline).await;
                    None
                })
                .await;
            if woke.is_none() {
                log::info!("Inhibit monitor: {owing} left query-end unanswered");
                return;
            }
        }
    }

    fn monitor_state(&self) -> HashMap<&'static str, Variant<'static>> {
        let locked = self.lock.lock().unwrap().locked();
        state(locked, self.phase())
    }

    fn phase(&self) -> Option<Phase> {
        self.ender.lock().unwrap().as_ref().map(|e| e.phase)
    }

    fn ended_by(&self, name: &str) -> bool {
        self.ender
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|e| e.name == name)
    }

    /// Wake [`Inhibits::answered`] to count again: a monitor answered or went.
    fn wake(&self) {
        let _ = self.answers.0.try_send(());
    }

    /// Make `ender` the one ending the session at `phase`, or none; whether the ender changed,
    /// and whether the monitors moved to query-end. The same ender keeps a later phase; only a
    /// query-end takes another's end over. Each monitor moved to query-end owes an answer.
    async fn end_by(&self, conn: &zbus::Connection, ender: Option<(&str, Phase)>) -> (bool, bool) {
        let (took, asks, now) = {
            let mut was = self.ender.lock().unwrap();
            let before = was.as_ref().map(|e| e.phase);
            let took = was.as_ref().map(|e| e.name.as_str()) != ender.map(|(n, _)| n);
            if took && before.is_some() && ender.is_some_and(|(_, p)| p == Phase::Ending) {
                return (false, false);
            }
            let now = ender.map(|(name, phase)| Ender {
                name: name.to_string(),
                phase: match before {
                    Some(b) if !took => b.max(phase),
                    _ => phase,
                },
            });
            if *was == now {
                return (false, false);
            }
            let after = now.as_ref().map(|e| e.phase);
            let asks = after == Some(Phase::QueryEnd) && before != after;
            *was = now;
            if asks {
                *self.unanswered.lock().unwrap() =
                    self.monitors.lock().unwrap().keys().cloned().collect();
            } else if after != Some(Phase::QueryEnd) {
                self.unanswered.lock().unwrap().clear();
            }
            (took, asks, (before != after).then_some(after))
        };
        if took {
            log::info!(
                "Inhibit monitor: session ending by {:?}",
                ender.map(|(n, _)| n)
            );
        }
        if let Some(phase) = now {
            log::info!("Inhibit monitor: session-state {}", session_state(phase));
            emit_all(conn, self).await;
        }
        (took, asks)
    }

    /// Call the end off when `ender`, which just took it, has already left the bus: its leaving
    /// may have been handled before it took the end.
    async fn unless_gone(&self, conn: &zbus::Connection, ender: &str) {
        let here = match zbus::fdo::DBusProxy::new(conn).await {
            Ok(bus) => match zbus::names::BusName::try_from(ender) {
                Ok(name) => bus.name_has_owner(name).await.unwrap_or(true),
                Err(_) => false,
            },
            Err(_) => true,
        };
        if !here && self.ended_by(ender) {
            log::info!("Inhibit monitor: {ender} left the bus before it ended the session");
            self.end_by(conn, None).await;
        }
    }

    /// Applies `change` to the lock's sources; the lock when it moved. A lock ends the shares
    /// programs may still go on with.
    fn change_lock(&self, change: impl FnOnce(&mut LockSources)) -> Option<bool> {
        let mut sources = self.lock.lock().unwrap();
        let before = sources.locked();
        change(&mut sources);
        let after = sources.locked();
        drop(sources);
        if after && !before {
            self.shares.end_all();
        }
        (after != before).then_some(after)
    }

    /// Applies `change` to the lock's sources and tells every monitor session when the lock moves.
    async fn set_lock(&self, conn: &zbus::Connection, change: impl FnOnce(&mut LockSources)) {
        if let Some(locked) = self.change_lock(change) {
            log::info!("Inhibit monitor: screensaver-active {locked}");
            emit_all(conn, self).await;
        }
    }
}

#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    Take,
    Release(u32),
}

/// The pure part of the idle task: how many inhibitions share the cookie and the cookie itself.
/// Messages are handled one at a time, each to its end, so a release never overtakes its take.
#[derive(Default)]
struct IdleCount {
    holders: usize,
    cookie: Option<u32>,
}

impl IdleCount {
    fn up(&mut self) -> Step {
        self.holders += 1;
        if self.cookie.is_none() {
            Step::Take
        } else {
            Step::Nothing
        }
    }

    fn taken(&mut self, cookie: Option<u32>) -> bool {
        match cookie {
            Some(c) => self.cookie = Some(c),
            None => self.holders -= 1,
        }
        cookie.is_some()
    }

    fn down(&mut self) -> Step {
        self.holders = self.holders.saturating_sub(1);
        match self.cookie {
            Some(c) if self.holders == 0 => {
                self.cookie = None;
                Step::Release(c)
            }
            _ => Step::Nothing,
        }
    }
}

/// Own the idle cookie: take it for the first holder, give it back after the last.
pub async fn run_idle(conn: zbus::Connection, rx: async_channel::Receiver<IdleMsg>) {
    let mut count = IdleCount::default();
    while let Ok(msg) = rx.recv().await {
        match msg {
            IdleMsg::Take { app, reason, reply } => {
                let held = match count.up() {
                    Step::Take => {
                        let cookie = screensaver_inhibit(&conn, &app, &reason)
                            .await
                            .map_err(|e| log::warn!("Inhibit idle: {e}"))
                            .ok();
                        count.taken(cookie)
                    }
                    _ => true,
                };
                let _ = reply.send(held).await;
            }
            IdleMsg::Release => {
                if let Step::Release(cookie) = count.down() {
                    screensaver_uninhibit(&conn, cookie).await;
                }
            }
        }
    }
}

pub struct Inhibit {
    pub shared: Shared,
    pub frontend: crate::Frontend,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Inhibit")]
impl Inhibit {
    #[allow(clippy::too_many_arguments)]
    async fn inhibit(
        &self,
        handle: ObjectPath<'_>,
        app_id: String,
        _window: String,
        flags: u32,
        options: HashMap<String, Variant<'_>>,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        crate::check_handle(&handle, crate::REQUEST_PREFIX)?;
        let reason = match options.get("reason") {
            Some(Variant::Str(s)) => clip(s.as_str()),
            _ => String::new(),
        };
        let who = if app_id.is_empty() {
            "unknown"
        } else {
            &app_id
        };
        // The reason may quote an unsaved text.
        log::info!("Inhibit {} for {who:?}: flags {flags}", handle.as_str());
        if flags & FLAG_SWITCH != 0 {
            log::info!("Inhibit: User Switch is not held");
        }
        let owner = crate::sender(&hdr);
        let key = handle.to_string();
        // The Request is served before anything is awaited: the frontend hands the app its
        // handle first, and a Close it passes on meanwhile takes this entry out, so what is
        // taken below is given back.
        let pending = Held {
            owner: owner.clone(),
            ..Held::default()
        };
        let old = self
            .shared
            .held
            .lock()
            .unwrap()
            .insert(key.clone(), pending);
        if let Some(old) = old {
            self.shared.release(old);
        }
        let request = InhibitRequest {
            path: key.clone(),
            shared: self.shared.clone(),
        };
        if let Err(e) = server.at(handle.clone(), request).await {
            self.shared.held.lock().unwrap().remove(&key);
            return Err(e.into());
        }
        let held = match take(&self.shared, conn, &handle, &app_id, flags, &reason).await {
            Ok(held) => Held {
                owner: owner.clone(),
                ..held
            },
            Err(e) => {
                self.shared.held.lock().unwrap().remove(&key);
                let _ = server.remove::<InhibitRequest, _>(&handle).await;
                return Err(e);
            }
        };
        let closed = match self.shared.held.lock().unwrap().get_mut(&key) {
            Some(slot) => {
                *slot = held;
                None
            }
            None => Some(held),
        };
        if let Some(held) = closed {
            log::info!("Inhibit {key}: closed before it was held");
            self.shared.release(held);
        }
        left(conn, &self.frontend, &self.shared, &owner).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn create_monitor(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        app_id: String,
        _window: String,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<u32> {
        self.frontend.check(&hdr).await?;
        crate::check_session(&session_handle)?;
        log::info!("Inhibit monitor {} for {app_id:?}", session_handle.as_str());
        self.shared
            .monitors
            .lock()
            .unwrap()
            .insert(session_handle.to_string(), crate::sender(&hdr));
        let monitor = Monitor {
            path: session_handle.clone().into(),
            shared: self.shared.clone(),
        };
        server.at(session_handle.clone(), monitor).await?;
        left(conn, &self.frontend, &self.shared, &crate::sender(&hdr)).await?;
        let (conn2, shared) = (conn.clone(), self.shared.clone());
        let path: OwnedObjectPath = session_handle.into();
        zruntime::spawn(async move {
            async_io::Timer::after(FIRST_STATE_DELAY).await;
            // Unless the frontend closed it in the meantime.
            if shared.monitors.lock().unwrap().contains_key(path.as_str()) {
                emit_state(&conn2, &path, shared.monitor_state()).await;
            }
        })
        .detach();
        Ok(crate::RESPONSE_OK)
    }

    async fn query_end_response(
        &self,
        session_handle: ObjectPath<'_>,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        let owed = (self.shared.unanswered.lock().unwrap()).remove(session_handle.as_str());
        if owed {
            self.shared.wake();
        }
        Ok(())
    }

    #[zbus(signal)]
    async fn state_changed(
        emitter: &SignalEmitter<'_>,
        session_handle: ObjectPath<'_>,
        state: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<()>;
}

/// What `flags` ask for, for the app `app_id` of request `handle`: a call that cannot hold one
/// of them holds none.
async fn take(
    shared: &Inhibits,
    conn: &zbus::Connection,
    handle: &ObjectPath<'_>,
    app_id: &str,
    flags: u32,
    reason: &str,
) -> zbus::fdo::Result<Held> {
    let who = if app_id.is_empty() { "unknown" } else { app_id };
    let mut held = Held::default();
    if flags & FLAG_LOGOUT != 0 {
        let pid = app_pid(conn, handle).await;
        held.logout = Some((app_id.to_string(), reason.to_string(), pid));
    }
    if flags & FLAG_SUSPEND != 0 {
        let fd = sleep_inhibit(who, reason).await.map_err(|e| {
            log::warn!("Inhibit suspend: {e}");
            zbus::fdo::Error::Failed(format!("{LOGIND}: {e}"))
        })?;
        held.sleep = Some(fd);
    }
    if flags & FLAG_IDLE != 0 {
        if !shared.take_idle(who, reason).await {
            return Err(zbus::fdo::Error::Failed(format!(
                "{SCREENSAVER} refused inhibition"
            )));
        }
        held.idle = true;
    }
    Ok(held)
}

fn state(locked: bool, phase: Option<Phase>) -> HashMap<&'static str, Variant<'static>> {
    HashMap::from([
        ("screensaver-active", Variant::Bool(locked)),
        ("session-state", Variant::U32(session_state(phase))),
    ])
}

fn session_state(phase: Option<Phase>) -> u32 {
    match phase {
        None => SESSION_RUNNING,
        Some(Phase::QueryEnd) => SESSION_QUERY_END,
        Some(Phase::Ending) => SESSION_ENDING,
    }
}

async fn emit_state(
    conn: &zbus::Connection,
    session: &ObjectPath<'_>,
    state: HashMap<&'static str, Variant<'static>>,
) {
    let Ok(emitter) = SignalEmitter::new(conn, crate::PATH) else {
        return;
    };
    if let Err(e) = Inhibit::state_changed(&emitter, session.clone(), state).await {
        log::warn!("Inhibit monitor {}: {e}", session.as_str());
    }
}

async fn emit_all(conn: &zbus::Connection, shared: &Inhibits) {
    let paths: Vec<String> = shared.monitors.lock().unwrap().keys().cloned().collect();
    for p in paths {
        if let Ok(p) = ObjectPath::try_from(p.as_str()) {
            emit_state(conn, &p, shared.monitor_state()).await;
        }
    }
}

/// What the compositor asks while it ends the session: Reprise's own interface on the portal's
/// object, answered only to the process `compositor`.
pub struct SessionEnd {
    pub shared: Shared,
    pub compositor: u32,
}

#[zbus::interface(name = "org.reprise.SessionEnd")]
impl SessionEnd {
    /// The logout inhibitors held now, as (app id, reason, pid). `ending` moves the monitors to
    /// query-end, or leaves them at ending after the caller's `Closing`; the call that moves them
    /// answers once each monitor answered ([`QUERY_END_ANSWER`] at most), so a hold taken before
    /// the answer is listed. Only the caller that moved them moves them back to running, with
    /// `ending` false or by leaving the bus ([`release_owned_by`]); another caller's `ending`
    /// takes the end over, at query-end. An `ending` in the portal's first [`MONITORS_BACK`]
    /// waits it out first.
    async fn query(
        &self,
        ending: bool,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<Vec<(String, String, u32)>> {
        let sender = self.compositor(&hdr, conn).await?;
        if ending {
            // A query can come before the frontend's NameOwnerChanged reaches `watch_frontends`.
            let frontend = reprisebus::name_owner(conn, crate::FRONTEND).await;
            self.shared.frontend_owner(frontend.as_deref());
            self.shared.monitors_back().await;
            // Counted from before the monitors move, so the bus round trips come out of it.
            let deadline = std::time::Instant::now() + self.shared.query_end_answer;
            let to = Some((sender, Phase::QueryEnd));
            let (took, asks) = self.shared.end_by(conn, to).await;
            if took {
                self.shared.unless_gone(conn, sender).await;
            }
            if asks {
                self.shared.answered(deadline).await;
            }
        } else if self.shared.ended_by(sender) {
            self.shared.end_by(conn, None).await;
        }
        Ok(self.shared.logout_holders())
    }

    /// As `Query(true)` once the session's programs are closing: the monitors go to ending, and
    /// no answer is awaited. It starts an end or moves the caller's own; another's is left alone.
    async fn closing(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<Vec<(String, String, u32)>> {
        let sender = self.compositor(&hdr, conn).await?;
        let (took, _) = self
            .shared
            .end_by(conn, Some((sender, Phase::Ending)))
            .await;
        if took {
            self.shared.unless_gone(conn, sender).await;
        }
        Ok(self.shared.logout_holders())
    }
}

impl SessionEnd {
    /// The caller in `hdr`, refused unless it is the compositor's process.
    async fn compositor<'h>(
        &self,
        hdr: &'h zbus::message::Header<'_>,
        conn: &zbus::Connection,
    ) -> zbus::fdo::Result<&'h str> {
        let sender = hdr.sender().map_or("", |s| s.as_str());
        if !reprisebus::peer::is_process(conn, sender, self.compositor)
            .await
            .unwrap_or(false)
        {
            return Err(zbus::fdo::Error::AccessDenied(format!(
                "{sender} is not the compositor"
            )));
        }
        Ok(sender)
    }
}

/// Follows the desktop's lock for every monitor session: the compositor `pid`'s, with its logind
/// session's `LockedHint` standing in while that can't be read.
pub async fn watch_lock(conn: zbus::Connection, shared: Shared, pid: u32) {
    let hint = async {
        let system = until_answered("no system bus", zbus::Connection::system).await;
        follow_hint(&conn, &system, &shared, pid).await
    };
    futures_lite::future::zip(follow_desktop(&conn, &shared, pid), hint).await;
}

/// `ask` again every [`RETRY`] until it succeeds; the first failure is logged as `what`.
async fn until_answered<T, F: Future<Output = zbus::Result<T>>>(
    what: &str,
    mut ask: impl FnMut() -> F,
) -> T {
    let mut logged = false;
    loop {
        match ask().await {
            Ok(answer) => return answer,
            Err(e) if !logged => {
                log::warn!("Inhibit monitor: {what} ({e}); asking again until it answers");
                logged = true;
            }
            Err(_) => {}
        }
        async_io::Timer::after(RETRY).await;
    }
}

async fn follow_desktop(conn: &zbus::Connection, shared: &Shared, pid: u32) {
    use reprisebus::desklock::Lock;
    let report = |lock: Lock| async move {
        let desktop = match lock {
            Lock::Locked => Some(true),
            Lock::Unlocked => Some(false),
            Lock::Unknown(why) => {
                log::warn!("Inhibit monitor: the desktop's lock is unknown: {why}");
                None
            }
        };
        shared.set_lock(conn, |s| s.desktop = desktop).await;
    };
    let ended = reprisebus::desklock::follow(conn, || Ok(pid), &report).await;
    report(Lock::Unknown(ended)).await;
}

/// The `LockedHint` a `PropertiesChanged` from a logind session carries: Some(value) when it
/// changed, Some(None) when it must be read again, None when the signal is about other properties.
fn locked_hint_change(
    iface: &str,
    changed: &HashMap<String, zbus::OwnedVariant>,
    invalidated: &[String],
) -> Option<Option<bool>> {
    if iface != LOGIND_SESSION {
        return None;
    }
    if let Some(v) = changed.get("LockedHint") {
        return Some(bool::try_from(v.clone()).ok());
    }
    invalidated
        .iter()
        .any(|p| p == "LockedHint")
        .then_some(None)
}

/// The session's `LockedHint`; None when logind cannot say.
async fn read_locked(system: &zbus::Connection, session: &ObjectPath<'_>) -> Option<bool> {
    let reply = system
        .call_method(
            Some(LOGIND),
            session,
            Some(PROPERTIES),
            "Get",
            &(LOGIND_SESSION, "LockedHint"),
        )
        .await
        .ok()?;
    let v: zbus::OwnedVariant = reply.body().deserialize().ok()?;
    bool::try_from(v).ok()
}

/// Follows `LockedHint` on `system` for the logind session of the compositor `pid`.
async fn follow_hint(
    conn: &zbus::Connection,
    system: &zbus::Connection,
    shared: &Shared,
    pid: u32,
) {
    use futures_lite::StreamExt;
    let session = until_answered("no logind session for the compositor", || async {
        let reply = system
            .call_method(
                Some(LOGIND),
                LOGIND_PATH,
                Some(LOGIND_MANAGER),
                "GetSessionByPID",
                &(pid,),
            )
            .await;
        match reply {
            Ok(reply) => reply.body().deserialize::<OwnedObjectPath>().map(Some),
            Err(e) if reprisebus::error::name(&e).is_some_and(|n| n == NO_SESSION) => Ok(None),
            Err(e) => Err(e),
        }
    })
    .await;
    let Some(session) = session else {
        log::warn!(
            "Inhibit monitor: the compositor is in no logind session; no LockedHint stands in"
        );
        return;
    };
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .path(session.clone())
        .add_arg(LOGIND_SESSION)
        .build()
        .map(Into::into);
    let rules = match rule {
        Ok(r) => vec![r],
        Err(e) => {
            log::warn!("Inhibit monitor: {e}");
            return;
        }
    };
    let mut signals = reprisebus::signals(system, LOGIND, rules).await;
    let set = |hint: Option<bool>| shared.set_lock(conn, move |s| s.hint = hint);
    set(read_locked(system, &session).await).await;
    while let Some(sig) = signals.next().await {
        let hint = match sig {
            reprisebus::Signal::OwnerChanged => None,
            reprisebus::Signal::Message(m) => {
                type Changed = (String, HashMap<String, zbus::OwnedVariant>, Vec<String>);
                let Ok((iface, changed, invalidated)) = m.body().deserialize::<Changed>() else {
                    continue;
                };
                match locked_hint_change(&iface, &changed, &invalidated) {
                    Some(hint) => hint,
                    None => continue,
                }
            }
        };
        let hint = match hint {
            Some(hint) => Some(hint),
            None => read_locked(system, &session).await,
        };
        set(hint).await;
    }
}

/// The unique name of the app a request `handle` was made for: the frontend names a request
/// `/org/freedesktop/portal/desktop/request/SENDER/TOKEN`, SENDER the app's unique name without
/// its colon and with `_` for each dot.
fn request_sender(handle: &str) -> Option<String> {
    let sender = handle
        .strip_prefix(crate::REQUEST_PREFIX)?
        .split('/')
        .next()?;
    let unique = !sender.is_empty() && sender.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    unique.then(|| format!(":{}", sender.replace('_', ".")))
}

/// The pid of the app whose request `handle` is, 0 when the bus can't say.
async fn app_pid(conn: &zbus::Connection, handle: &ObjectPath<'_>) -> u32 {
    match request_sender(handle.as_str()) {
        Some(app) => holder_pid(reprisebus::peer::placed_pid(conn, &app).await),
        None => 0,
    }
}

/// The pid a logout hold names. A Flatpak's bus connection is its bus proxy's, which draws no
/// window, so it names 0 and the compositor matches the hold by app id; a snap talks to the bus
/// itself and keeps its pid.
fn holder_pid(placed: Option<(u32, Placement)>) -> u32 {
    match placed {
        Some((pid, Placement::Host { .. } | Placement::Snap { .. })) => pid,
        _ => 0,
    }
}

fn clip(reason: &str) -> String {
    reason.chars().take(REASON_CHARS).collect()
}

async fn screensaver_inhibit(conn: &zbus::Connection, who: &str, why: &str) -> zbus::Result<u32> {
    let why = if why.is_empty() { "Inhibited" } else { why };
    conn.call_method(
        Some(SCREENSAVER),
        SCREENSAVER_PATH,
        Some(SCREENSAVER),
        "Inhibit",
        &(who, why),
    )
    .await?
    .body()
    .deserialize::<u32>()
}

async fn screensaver_uninhibit(conn: &zbus::Connection, cookie: u32) {
    let _ = conn
        .call_method(
            Some(SCREENSAVER),
            SCREENSAVER_PATH,
            Some(SCREENSAVER),
            "UnInhibit",
            &(cookie,),
        )
        .await;
}

async fn sleep_inhibit(who: &str, why: &str) -> zbus::Result<OwnedFd> {
    let why = if why.is_empty() { "Inhibited" } else { why };
    let system = zbus::Connection::system().await?;
    let reply = system
        .call_method(
            Some(LOGIND),
            LOGIND_PATH,
            Some(LOGIND_MANAGER),
            "Inhibit",
            &("sleep", who, why, "block"),
        )
        .await?;
    let fd: zbus::OwnedFd = reply.body().deserialize()?;
    Ok(fd.into())
}

/// Release every inhibition and monitor session `owner` made; for a frontend that left the bus.
/// Called once a call stored an entry for `owner`: when `owner` no longer owns `FRONTEND`,
/// `watch_frontends` may have released before the entry landed, so `owner`'s entries go here.
async fn left(
    conn: &zbus::Connection,
    frontend: &crate::Frontend,
    shared: &Shared,
    owner: &str,
) -> zbus::fdo::Result<()> {
    if frontend.owns(owner) {
        return Ok(());
    }
    release_owned_by(conn, shared, owner).await;
    Err(zbus::fdo::Error::Failed(format!("{owner} left the bus")))
}

pub async fn release_owned_by(conn: &zbus::Connection, shared: &Shared, owner: &str) {
    let gone: Vec<(String, Held)> = shared
        .held
        .lock()
        .unwrap()
        .extract_if(|_, h| h.owner == owner)
        .collect();
    for (key, h) in gone {
        log::info!("Inhibit {key}: {owner} left the bus");
        shared.release(h);
        let _ = conn
            .object_server()
            .remove::<InhibitRequest, _>(key.as_str())
            .await;
    }
    let monitors: Vec<String> = shared
        .monitors
        .lock()
        .unwrap()
        .extract_if(|_, o| o == owner)
        .map(|(path, _)| path)
        .collect();
    for path in monitors {
        log::info!("Inhibit monitor {path}: {owner} left the bus");
        let _ = conn
            .object_server()
            .remove::<Monitor, _>(path.as_str())
            .await;
        shared.wake();
    }
    if shared.ended_by(owner) {
        log::info!("Inhibit monitor: {owner}, ending the session, left the bus");
        shared.end_by(conn, None).await;
    }
}

struct InhibitRequest {
    path: String,
    shared: Shared,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl InhibitRequest {
    async fn close(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> zbus::fdo::Result<()> {
        let owner = (self.shared.held.lock().unwrap().get(&self.path)).map(|h| h.owner.clone());
        crate::check_owner(&hdr, owner.as_deref())?;
        log::info!("Inhibit {} closed", self.path);
        let held = self.shared.held.lock().unwrap().remove(&self.path);
        if let Some(h) = held {
            self.shared.release(h);
        }
        let _ = server.remove::<InhibitRequest, _>(self.path.as_str()).await;
        Ok(())
    }
}

struct Monitor {
    path: OwnedObjectPath,
    shared: Shared,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Session")]
impl Monitor {
    async fn close(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let owner = (self.shared.monitors.lock().unwrap())
            .get(self.path.as_str())
            .cloned();
        crate::check_owner(&hdr, owner.as_deref())?;
        log::info!("Inhibit monitor {} closed", self.path.as_str());
        self.shared
            .monitors
            .lock()
            .unwrap()
            .remove(self.path.as_str());
        self.shared.wake();
        let _ = Monitor::closed(&emitter).await;
        let _ = server.remove::<Monitor, _>(self.path.as_str()).await;
        Ok(())
    }

    #[zbus(signal)]
    async fn closed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lockmode::tests::{Bus, bus, connect};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn reasons_are_clipped_by_chars() {
        assert_eq!(clip("short"), "short");
        let long = "é".repeat(100);
        assert_eq!(clip(&long).chars().count(), REASON_CHARS);
    }

    #[test]
    fn the_cookie_is_taken_for_the_first_holder_and_given_back_after_the_last() {
        let mut c = IdleCount::default();
        assert_eq!(c.up(), Step::Take);
        assert!(c.taken(Some(7)));
        for _ in 0..9 {
            assert_eq!(c.up(), Step::Nothing, "later holders share the cookie");
        }
        for _ in 0..9 {
            assert_eq!(c.down(), Step::Nothing, "the cookie stays while one holds");
        }
        assert_eq!(c.down(), Step::Release(7));
        assert_eq!(
            c.down(),
            Step::Nothing,
            "a stray release gives back nothing"
        );
        assert_eq!(c.up(), Step::Take, "the next holder takes a new cookie");
    }

    #[test]
    fn a_monitor_state_is_running_with_the_lock_as_the_screensaver() {
        let s = state(true, None);
        assert_eq!(s["screensaver-active"], Variant::Bool(true));
        assert_eq!(s["session-state"], Variant::U32(1));
        assert_eq!(
            state(false, None)["screensaver-active"],
            Variant::Bool(false)
        );
        assert_eq!(
            state(false, Some(Phase::QueryEnd))["session-state"],
            Variant::U32(2),
            "a session end asking the programs is query-end"
        );
        assert_eq!(
            state(false, Some(Phase::Ending))["session-state"],
            Variant::U32(3),
            "a session end closing the programs is ending"
        );
    }

    #[test]
    fn logout_holders_list_only_logout_inhibitions() {
        let (shared, _rx) = shared();
        let held = |logout: Option<(&str, &str)>| Held {
            logout: logout.map(|(a, r)| (a.to_string(), r.to_string(), 7)),
            ..Held::default()
        };
        {
            let mut h = shared.held.lock().unwrap();
            h.insert(
                "/r/2".into(),
                held(Some(("org.gnome.TextEditor", "Unsaved"))),
            );
            h.insert("/r/1".into(), held(Some(("", "Burning a disc"))));
            h.insert("/r/3".into(), held(None));
        }
        assert_eq!(
            shared.logout_holders(),
            [
                (String::new(), "Burning a disc".to_string(), 7),
                ("org.gnome.TextEditor".to_string(), "Unsaved".to_string(), 7),
            ]
        );
    }

    #[test]
    fn logout_holders_list_at_most_eight_holds_of_one_app() {
        let (shared, _rx) = shared();
        let held = |app: &str, pid| Held {
            logout: Some((app.to_string(), String::new(), pid)),
            ..Held::default()
        };
        {
            let mut h = shared.held.lock().unwrap();
            for i in 0..1000 {
                h.insert(format!("/r/a{i:04}"), held("org.example.Flood", 7 + i % 10));
            }
            for i in 0..10 {
                h.insert(format!("/r/b{i}"), held("", 7 + i % 2));
            }
            h.insert("/r/c".into(), held("org.gnome.TextEditor", 7));
        }
        let listed = shared.logout_holders();
        let of = |app: &str, pid: Option<u32>| {
            (listed.iter())
                .filter(|l| l.0 == app && pid.is_none_or(|p| l.2 == p))
                .count()
        };
        assert_eq!(of("org.example.Flood", None), 8);
        assert_eq!(
            of("", Some(7)),
            5,
            "an app with no app id counts per process"
        );
        assert_eq!(of("", Some(8)), 5);
        assert_eq!(of("org.gnome.TextEditor", None), 1);
    }

    #[test]
    fn a_requests_app_is_the_unique_name_its_handle_names() {
        let sender = |h: &str| request_sender(h);
        assert_eq!(
            sender("/org/freedesktop/portal/desktop/request/1_234/reprise_0").as_deref(),
            Some(":1.234")
        );
        assert_eq!(
            sender("/org/freedesktop/portal/desktop/request/x_1/t"),
            None
        );
        assert_eq!(sender("/org/freedesktop/portal/desktop/request//t"), None);
        assert_eq!(
            sender("/org/freedesktop/portal/desktop/session/1_2/t"),
            None
        );
    }

    #[test]
    fn the_lock_is_known_only_once_a_source_answers_and_the_compositor_wins() {
        let s = |desktop, hint| LockSources { desktop, hint };
        assert!(!s(None, None).known_locked());
        assert!(s(None, None).locked(), "a monitor reads locked meanwhile");
        assert!(s(None, Some(true)).known_locked());
        assert!(s(Some(true), Some(false)).known_locked());
        assert!(!s(Some(false), Some(true)).known_locked());
    }

    #[test]
    fn only_a_locked_hint_change_moves_the_lock() {
        let owned = |b: bool| Variant::Bool(b).try_to_owned().unwrap();
        let changed = HashMap::from([("LockedHint".to_string(), owned(true))]);
        assert_eq!(
            locked_hint_change(LOGIND_SESSION, &changed, &[]),
            Some(Some(true))
        );
        let idle = HashMap::from([("IdleHint".to_string(), owned(true))]);
        assert_eq!(locked_hint_change(LOGIND_SESSION, &idle, &[]), None);
        assert_eq!(
            locked_hint_change(LOGIND_SESSION, &idle, &["LockedHint".to_string()]),
            Some(None),
            "an invalidated hint is read again"
        );
        assert_eq!(
            locked_hint_change("org.freedesktop.login1.User", &changed, &[]),
            None,
            "another interface's LockedHint is not the session's"
        );
    }

    #[test]
    fn a_refused_take_leaves_no_holder() {
        let mut c = IdleCount::default();
        assert_eq!(c.up(), Step::Take);
        assert!(!c.taken(None));
        assert_eq!(c.down(), Step::Nothing);
        assert_eq!(c.up(), Step::Take, "the next holder asks again");
        assert!(c.taken(Some(3)));
        assert_eq!(c.down(), Step::Release(3));
    }

    struct FakeSaver {
        calls: Arc<Mutex<Vec<String>>>,
        /// A frontend that leaves the bus while this inhibition is taken.
        leaving: Option<crate::Frontend>,
    }

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl FakeSaver {
        fn inhibit(&self, app: String, reason: String) -> u32 {
            if let Some(f) = &self.leaving {
                f.set(None);
            }
            self.calls
                .lock()
                .unwrap()
                .push(format!("inhibit {app} {reason}"));
            7
        }

        fn un_inhibit(&self, cookie: u32) {
            self.calls
                .lock()
                .unwrap()
                .push(format!("uninhibit {cookie}"));
        }
    }

    #[test]
    fn an_inhibition_whose_frontend_left_meanwhile_is_let_go() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            eprintln!("no dbus-daemon; skipped");
            return;
        };
        zbus::block_on(async {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let frontend = crate::Frontend::default();
            let _saver = zbus::connection::Builder::address(bus.1.as_str())
                .name(SCREENSAVER)
                .serve_at(
                    SCREENSAVER_PATH,
                    FakeSaver {
                        calls: calls.clone(),
                        leaving: Some(frontend.clone()),
                    },
                )
                .build()
                .await
                .unwrap();
            let (shared, rx) = super::shared();
            let client = crate::lockmode::tests::connect(&bus).await;
            frontend.set(client.unique_name().map(|n| n.to_string()));
            let portal = zbus::connection::Builder::address(bus.1.as_str())
                .serve_at(
                    crate::PATH,
                    Inhibit {
                        shared: shared.clone(),
                        frontend: frontend.clone(),
                    },
                )
                .build()
                .await
                .unwrap();
            let _ = frontend.conn.set(portal.clone());
            zruntime::spawn(run_idle(portal.clone(), rx)).detach();
            let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
            options.insert("reason", Variant::from("Playing"));
            let handle = "/org/freedesktop/portal/desktop/request/1_1/a";
            let call = client
                .call_method(
                    Some(portal.unique_name().unwrap().as_str()),
                    crate::PATH,
                    Some("org.freedesktop.impl.portal.Inhibit"),
                    "Inhibit",
                    &(
                        ObjectPath::try_from(handle).unwrap(),
                        "org.example.Player",
                        "",
                        FLAG_IDLE,
                        options,
                    ),
                )
                .await;
            assert!(call.is_err(), "the call fails once its frontend is gone");
            assert!(shared.held.lock().unwrap().is_empty());
            let served = portal
                .object_server()
                .interface::<_, InhibitRequest>(handle)
                .await;
            assert!(served.is_err(), "no Request object stays behind");
            for _ in 0..100 {
                if calls.lock().unwrap().len() == 2 {
                    break;
                }
                async_io::Timer::after(std::time::Duration::from_millis(10)).await;
            }
            assert_eq!(
                *calls.lock().unwrap(),
                ["inhibit org.example.Player Playing", "uninhibit 7"]
            );
        });
    }

    const IMPL: &str = "org.freedesktop.impl.portal.Inhibit";
    const IMPL_REQUEST: &str = "org.freedesktop.impl.portal.Request";

    /// A ScreenSaver that answers each Inhibit only once the test sends on its gate.
    struct GatedSaver {
        calls: Arc<Mutex<Vec<String>>>,
        gate: async_channel::Receiver<()>,
    }

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl GatedSaver {
        async fn inhibit(&self, app: String, _reason: String) -> u32 {
            self.calls.lock().unwrap().push(format!("inhibit {app}"));
            let _ = self.gate.recv().await;
            7
        }

        fn un_inhibit(&self, cookie: u32) {
            let call = format!("uninhibit {cookie}");
            self.calls.lock().unwrap().push(call);
        }
    }

    #[test]
    fn a_close_before_the_inhibit_is_done_leaves_nothing_held() {
        let Some(bus) = bus() else {
            return;
        };
        reprisebus::testbus::logged();
        zbus::block_on(async {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let (open, gate) = async_channel::unbounded();
            let saver = connect(&bus).await;
            let gated = GatedSaver {
                calls: calls.clone(),
                gate,
            };
            reprisebus::testbus::serve(&saver, SCREENSAVER_PATH, gated).await;
            saver.request_name(SCREENSAVER).await.unwrap();
            let (shared, rx) = super::shared();
            let frontend = crate::Frontend::default();
            let client = connect(&bus).await;
            frontend.set(client.unique_name().map(|n| n.to_string()));
            let portal = connect(&bus).await;
            let inhibit = Inhibit {
                shared: shared.clone(),
                frontend: frontend.clone(),
            };
            reprisebus::testbus::serve(&portal, crate::PATH, inhibit).await;
            let _ = frontend.conn.set(portal.clone());
            zruntime::spawn(run_idle(portal.clone(), rx)).detach();
            let dest = portal.unique_name().unwrap().to_string();
            let handle = "/org/freedesktop/portal/desktop/request/1_1/a";
            let options = HashMap::from([("reason", Variant::from("Dear diary"))]);
            let asked = zruntime::spawn({
                let (client, dest) = (client.clone(), dest.clone());
                async move {
                    let body = (
                        ObjectPath::try_from(handle).unwrap(),
                        "reprise-explorer",
                        "",
                        FLAG_LOGOUT | FLAG_IDLE,
                        options,
                    );
                    (client.call_method(
                        Some(dest.as_str()),
                        crate::PATH,
                        Some(IMPL),
                        "Inhibit",
                        &body,
                    ))
                    .await
                    .map(drop)
                }
            });
            for _ in 0..500 {
                if !calls.lock().unwrap().is_empty() {
                    break;
                }
                async_io::Timer::after(std::time::Duration::from_millis(10)).await;
            }
            assert_eq!(*calls.lock().unwrap(), ["inhibit reprise-explorer"]);
            let logged = reprisebus::testbus::logged();
            let said = |s: &str| logged.iter().any(|l| l.contains(s));
            assert!(said(
                "Inhibit /org/freedesktop/portal/desktop/request/1_1/a"
            ));
            assert!(!said("Dear diary"), "the reason may quote an unsaved text");
            let closed = client
                .call_method(
                    Some(dest.as_str()),
                    handle,
                    Some(IMPL_REQUEST),
                    "Close",
                    &(),
                )
                .await;
            assert!(closed.is_ok(), "the Close is answered: {closed:?}");
            open.send(()).await.unwrap();
            let _ = asked.await;
            assert!(shared.logout_holders().is_empty(), "no logout inhibitor");
            assert!(shared.held.lock().unwrap().is_empty());
            let served = portal
                .object_server()
                .interface::<_, InhibitRequest>(handle)
                .await;
            assert!(served.is_err(), "no Request object stays behind");
            for _ in 0..100 {
                if calls.lock().unwrap().len() == 2 {
                    break;
                }
                async_io::Timer::after(std::time::Duration::from_millis(10)).await;
            }
            assert_eq!(
                *calls.lock().unwrap(),
                ["inhibit reprise-explorer", "uninhibit 7"],
                "the idle cookie taken meanwhile is given back"
            );
        });
    }

    #[test]
    fn idle_round_trip_on_a_private_bus() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            eprintln!("no dbus-daemon; skipped");
            return;
        };
        zbus::block_on(async {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let _saver = zbus::connection::Builder::address(bus.1.as_str())
                .name(SCREENSAVER)
                .serve_at(
                    SCREENSAVER_PATH,
                    FakeSaver {
                        calls: calls.clone(),
                        leaving: None,
                    },
                )
                .build()
                .await
                .unwrap();
            let (shared, rx) = super::shared();
            let client = crate::lockmode::tests::connect(&bus).await;
            let frontend = crate::Frontend::default();
            frontend.set(client.unique_name().map(|n| n.to_string()));
            let portal = zbus::connection::Builder::address(bus.1.as_str())
                .serve_at(
                    crate::PATH,
                    Inhibit {
                        shared: shared.clone(),
                        frontend: frontend.clone(),
                    },
                )
                .build()
                .await
                .unwrap();
            let _ = frontend.conn.set(portal.clone());
            zruntime::spawn(run_idle(portal.clone(), rx)).detach();
            let dest = portal.unique_name().unwrap().to_string();
            let handles = [
                "/org/freedesktop/portal/desktop/request/1_1/a",
                "/org/freedesktop/portal/desktop/request/1_1/b",
            ];
            for handle in handles {
                let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
                options.insert("reason", Variant::from("Playing"));
                client
                    .call_method(
                        Some(dest.as_str()),
                        crate::PATH,
                        Some("org.freedesktop.impl.portal.Inhibit"),
                        "Inhibit",
                        &(
                            ObjectPath::try_from(handle).unwrap(),
                            "org.example.Player",
                            "",
                            FLAG_IDLE,
                            options,
                        ),
                    )
                    .await
                    .unwrap();
            }
            let close = |handle: &'static str| {
                let (client, dest) = (client.clone(), dest.clone());
                async move {
                    client
                        .call_method(
                            Some(dest.as_str()),
                            handle,
                            Some("org.freedesktop.impl.portal.Request"),
                            "Close",
                            &(),
                        )
                        .await
                        .unwrap();
                }
            };
            close(handles[0]).await;
            assert!(shared.take_idle("probe", "").await);
            shared.release(Held {
                idle: true,
                ..Held::default()
            });
            assert_eq!(
                *calls.lock().unwrap(),
                ["inhibit org.example.Player Playing"],
                "one cookie for both, kept while the second holds"
            );
            close(handles[1]).await;
            assert!(shared.take_idle("probe", "").await);
            assert!(shared.held.lock().unwrap().is_empty());
            assert_eq!(
                *calls.lock().unwrap(),
                [
                    "inhibit org.example.Player Playing",
                    "uninhibit 7",
                    "inhibit probe Inhibited"
                ]
            );
        });
    }

    struct Desktop(Arc<AtomicBool>);

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl Desktop {
        fn get_active(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }

        #[zbus(signal)]
        async fn active_changed(emitter: &SignalEmitter<'_>, active: bool) -> zbus::Result<()>;
    }

    /// The compositor's `org.freedesktop.ScreenSaver` on `bus`, served from this process.
    struct Compositor(zbus::Connection, Arc<AtomicBool>);

    impl Compositor {
        async fn on(bus: &Bus, active: bool) -> Compositor {
            let active = Arc::new(AtomicBool::new(active));
            let conn = zbus::connection::Builder::address(bus.1.as_str())
                .serve_at(SCREENSAVER_PATH, Desktop(active.clone()))
                .name(SCREENSAVER)
                .build()
                .await
                .unwrap();
            Compositor(conn, active)
        }

        async fn lock(&self, active: bool) {
            self.1.store(active, Ordering::SeqCst);
            let emitter = SignalEmitter::new(&self.0, SCREENSAVER_PATH).unwrap();
            Desktop::active_changed(&emitter, active).await.unwrap();
        }
    }

    const SESSION_PATH: &str = "/org/freedesktop/login1/session/_31";

    struct Manager;

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Manager {
        #[zbus(name = "GetSessionByPID")]
        fn get_session_by_pid(&self, _pid: u32) -> OwnedObjectPath {
            OwnedObjectPath::try_from(SESSION_PATH).unwrap()
        }
    }

    struct Session(bool);

    #[zbus::interface(name = "org.freedesktop.login1.Session")]
    impl Session {
        #[zbus(property)]
        fn locked_hint(&self) -> bool {
            self.0
        }
    }

    /// logind on `bus`, whose one session's `LockedHint` is `locked`.
    struct Logind(zbus::Connection);

    impl Logind {
        async fn on(bus: &Bus, locked: bool) -> Logind {
            let conn = zbus::connection::Builder::address(bus.1.as_str())
                .serve_at(LOGIND_PATH, Manager)
                .serve_at(SESSION_PATH, Session(locked))
                .name(LOGIND)
                .build()
                .await
                .unwrap();
            Logind(conn)
        }

        async fn hint(&self, locked: bool) {
            let session = self.0.object_server();
            let session = session.interface::<_, Session>(SESSION_PATH).await.unwrap();
            session.get_mut().await.0 = locked;
            let emitter = session.signal_emitter();
            session
                .get()
                .await
                .locked_hint_changed(emitter)
                .await
                .unwrap();
        }
    }

    const MONITOR: &str = "/org/freedesktop/portal/desktop/session/1_1/m";

    /// A portal on `bus`, which also stands in for the system bus, following the lock of the
    /// compositor `pid` with one monitor session; the frontend's `StateChanged` stream.
    async fn portal(bus: &Bus, pid: u32) -> (zbus::Connection, zbus::MessageStream) {
        let (portal, states, _) = portal_shared(bus, pid).await;
        (portal, states)
    }

    /// [`portal`], with its shared state.
    async fn portal_shared(bus: &Bus, pid: u32) -> (zbus::Connection, zbus::MessageStream, Shared) {
        let (shared, _rx) = super::shared();
        let client = connect(bus).await;
        let frontend = crate::Frontend::default();
        frontend.set(client.unique_name().map(|n| n.to_string()));
        let portal = zbus::connection::Builder::address(bus.1.as_str())
            .serve_at(
                crate::PATH,
                Inhibit {
                    shared: shared.clone(),
                    frontend: frontend.clone(),
                },
            )
            .serve_at(
                crate::PATH,
                SessionEnd {
                    shared: shared.clone(),
                    compositor: pid,
                },
            )
            .build()
            .await
            .unwrap();
        let _ = frontend.conn.set(portal.clone());
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.impl.portal.Inhibit")
            .member("StateChanged")
            .build()
            .unwrap();
        let states = zbus::MessageStream::for_match_rule(rule, &client, None)
            .await
            .unwrap();
        let request = "/org/freedesktop/portal/desktop/request/1_1/r";
        client
            .call_method(
                portal.unique_name().map(|n| n.as_str()),
                crate::PATH,
                Some("org.freedesktop.impl.portal.Inhibit"),
                "CreateMonitor",
                &(
                    ObjectPath::try_from(request).unwrap(),
                    ObjectPath::try_from(MONITOR).unwrap(),
                    "org.example.App",
                    "",
                ),
            )
            .await
            .unwrap();
        let (conn, system, followed) = (portal.clone(), connect(bus).await, shared.clone());
        zruntime::spawn(async move {
            let desktop = follow_desktop(&conn, &followed, pid);
            let hint = follow_hint(&conn, &system, &followed, pid);
            futures_lite::future::zip(desktop, hint).await;
        })
        .detach();
        (portal, states, shared)
    }

    /// Whether the frontend hears (screensaver-active, session-state) `want` within 5 s.
    async fn hears(states: &mut zbus::MessageStream, want: (bool, u32)) -> bool {
        use futures_lite::StreamExt;
        let until = async_io::Timer::after(std::time::Duration::from_secs(5));
        let heard = async {
            while let Some(Ok(m)) = states.next().await {
                type Body = (OwnedObjectPath, HashMap<String, zbus::OwnedVariant>);
                let (path, state): Body = m.body().deserialize().unwrap();
                assert_eq!(path.as_str(), MONITOR);
                let active = bool::try_from(state["screensaver-active"].clone()).unwrap();
                let session = u32::try_from(state["session-state"].clone()).unwrap();
                if (active, session) == want {
                    return true;
                }
            }
            false
        };
        futures_lite::future::or(heard, async {
            until.await;
            false
        })
        .await
    }

    /// Every (screensaver-active, session-state) the frontend hears up to the first query-end,
    /// within 5 s.
    async fn heard_until_query_end(states: &mut zbus::MessageStream) -> Vec<(bool, u32)> {
        use futures_lite::StreamExt;
        let mut heard = Vec::new();
        let until = async_io::Timer::after(std::time::Duration::from_secs(5));
        let listen = async {
            while let Some(Ok(m)) = states.next().await {
                type Body = (OwnedObjectPath, HashMap<String, zbus::OwnedVariant>);
                let (_, state): Body = m.body().deserialize().unwrap();
                let active = bool::try_from(state["screensaver-active"].clone()).unwrap();
                let session = u32::try_from(state["session-state"].clone()).unwrap();
                heard.push((active, session));
                if session == SESSION_QUERY_END {
                    return;
                }
            }
        };
        futures_lite::future::or(listen, async {
            until.await;
        })
        .await;
        heard
    }

    /// The compositor's `SessionEnd.Query(ending)`, from `caller`.
    async fn end_session(portal: &zbus::Connection, caller: &zbus::Connection, ending: bool) {
        caller
            .call_method(
                portal.unique_name().map(|n| n.as_str()),
                crate::PATH,
                Some("org.reprise.SessionEnd"),
                "Query",
                &(ending,),
            )
            .await
            .unwrap();
    }

    #[test]
    fn the_remote_sides_lock_reads_active() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let compositor = Compositor::on(&bus, false).await;
            let (_portal, mut states) = portal(&bus, std::process::id()).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            compositor.lock(true).await;
            assert!(hears(&mut states, (true, SESSION_RUNNING)).await);
            compositor.lock(false).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
        });
    }

    #[test]
    fn an_unverified_owner_reads_logind_locked_hint() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let logind = Logind::on(&bus, false).await;
            let _stranger = Compositor::on(&bus, true).await;
            let (_portal, mut states) = portal(&bus, 1).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            logind.hint(true).await;
            assert!(hears(&mut states, (true, SESSION_RUNNING)).await);
            logind.hint(false).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
        });
    }

    #[test]
    fn a_logind_that_answers_late_still_stands_in() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let _stranger = Compositor::on(&bus, false).await;
            let (_portal, mut states) = portal(&bus, 1).await;
            async_io::Timer::after(std::time::Duration::from_millis(300)).await;
            let _logind = Logind::on(&bus, false).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
        });
    }

    #[test]
    fn a_verified_compositor_wins_over_locked_hint() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let logind = Logind::on(&bus, true).await;
            let _compositor = Compositor::on(&bus, false).await;
            let (portal, mut states) = portal(&bus, std::process::id()).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            logind.hint(false).await;
            logind.hint(true).await;
            // Time for a hint that wrongly won to reach the monitors before the query-end fence.
            async_io::Timer::after(std::time::Duration::from_millis(300)).await;
            end_session(&portal, &connect(&bus).await, true).await;
            let heard = heard_until_query_end(&mut states).await;
            assert_eq!(heard.last(), Some(&(false, SESSION_QUERY_END)), "{heard:?}");
            assert!(heard.iter().all(|(active, _)| !active), "{heard:?}");
        });
    }

    /// The compositor's `SessionEnd.Closing()`, from `caller`.
    async fn closing(portal: &zbus::Connection, caller: &zbus::Connection) {
        caller
            .call_method(
                portal.unique_name().map(|n| n.as_str()),
                crate::PATH,
                Some("org.reprise.SessionEnd"),
                "Closing",
                &(),
            )
            .await
            .unwrap();
    }

    #[test]
    fn a_session_end_goes_from_query_end_to_ending_once_closing_and_back_to_running() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let _compositor = Compositor::on(&bus, false).await;
            let (portal, mut states, shared) = portal_shared(&bus, std::process::id()).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            let caller = connect(&bus).await;
            end_session(&portal, &caller, true).await;
            assert!(hears(&mut states, (false, SESSION_QUERY_END)).await);
            closing(&portal, &caller).await;
            assert!(hears(&mut states, (false, SESSION_ENDING)).await);
            end_session(&portal, &caller, true).await;
            assert_eq!(
                shared.phase(),
                Some(Phase::Ending),
                "the closing caller's next query leaves it ending"
            );
            end_session(&portal, &caller, false).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
        });
    }

    #[test]
    fn a_session_end_called_off_while_asking_goes_back_to_running() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let _compositor = Compositor::on(&bus, false).await;
            let (portal, mut states, shared) = portal_shared(&bus, std::process::id()).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            let caller = connect(&bus).await;
            end_session(&portal, &caller, true).await;
            assert!(hears(&mut states, (false, SESSION_QUERY_END)).await);
            end_session(&portal, &caller, false).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            assert_eq!(shared.phase(), None);
        });
    }

    #[test]
    fn a_closing_first_end_awaits_no_answer_and_a_takeover_asks_again() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let _compositor = Compositor::on(&bus, false).await;
            let (portal, mut states, shared) = portal_shared(&bus, std::process::id()).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            let (first, second) = (connect(&bus).await, connect(&bus).await);
            let asked = std::time::Instant::now();
            closing(&portal, &first).await;
            assert!(
                asked.elapsed() < QUERY_END_ANSWER,
                "Closing waits on no monitor"
            );
            assert_eq!(shared.owing(), 0, "no monitor owes an answer at ending");
            assert!(hears(&mut states, (false, SESSION_ENDING)).await);
            end_session(&portal, &second, true).await;
            assert!(hears(&mut states, (false, SESSION_QUERY_END)).await);
            assert_eq!(
                shared.owing(),
                1,
                "the takeover's query-end is owed an answer"
            );
            closing(&portal, &first).await;
            end_session(&portal, &first, false).await;
            assert!(
                shared.ended_by(second.unique_name().unwrap()),
                "the caller that lost the end leaves it alone"
            );
            assert_eq!(shared.phase(), Some(Phase::QueryEnd));
        });
    }

    #[test]
    fn a_lock_while_the_session_ends_keeps_query_end() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let compositor = Compositor::on(&bus, false).await;
            let (portal, mut states) = portal(&bus, std::process::id()).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            let caller = connect(&bus).await;
            end_session(&portal, &caller, true).await;
            assert!(hears(&mut states, (false, SESSION_QUERY_END)).await);
            compositor.lock(true).await;
            assert!(hears(&mut states, (true, SESSION_QUERY_END)).await);
            end_session(&portal, &caller, false).await;
            assert!(hears(&mut states, (true, SESSION_RUNNING)).await);
        });
    }

    #[test]
    fn an_end_taken_by_a_caller_already_gone_is_called_off_at_once() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let _compositor = Compositor::on(&bus, false).await;
            let (portal, mut states, shared) = portal_shared(&bus, std::process::id()).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            let gone = ":1.99999";
            shared.end_by(&portal, Some((gone, Phase::QueryEnd))).await;
            assert!(hears(&mut states, (false, SESSION_QUERY_END)).await);
            shared.unless_gone(&portal, gone).await;
            assert_eq!(shared.phase(), None);
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            let here = connect(&bus).await;
            let name = here.unique_name().unwrap().to_string();
            shared.end_by(&portal, Some((&name, Phase::QueryEnd))).await;
            shared.unless_gone(&portal, &name).await;
            assert!(shared.ended_by(&name), "a caller still here keeps it");
        });
    }

    #[test]
    fn only_the_caller_that_ended_the_session_calls_it_off_and_its_leaving_does() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let _compositor = Compositor::on(&bus, false).await;
            let (portal, mut states, shared) = portal_shared(&bus, std::process::id()).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
            let (ender, other) = (connect(&bus).await, connect(&bus).await);
            end_session(&portal, &ender, true).await;
            assert!(hears(&mut states, (false, SESSION_QUERY_END)).await);
            end_session(&portal, &other, false).await;
            let name = |c: &zbus::Connection| c.unique_name().unwrap().to_string();
            release_owned_by(&portal, &shared, &name(&other)).await;
            assert!(
                shared.ended_by(&name(&ender)),
                "another caller leaves the end alone"
            );
            release_owned_by(&portal, &shared, &name(&ender)).await;
            assert!(hears(&mut states, (false, SESSION_RUNNING)).await);
        });
    }

    #[test]
    fn a_session_end_query_from_another_process_is_refused() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let _compositor = Compositor::on(&bus, false).await;
            let (portal, _states) = portal(&bus, u32::MAX).await;
            let refused = connect(&bus)
                .await
                .call_method(
                    portal.unique_name().map(|n| n.as_str()),
                    crate::PATH,
                    Some("org.reprise.SessionEnd"),
                    "Query",
                    &(true,),
                )
                .await
                .unwrap_err();
            assert!(
                matches!(
                    zbus::fdo::Error::from(refused),
                    zbus::fdo::Error::AccessDenied(_)
                ),
                "only the compositor's process may query the session end"
            );
            let refused = connect(&bus)
                .await
                .call_method(
                    portal.unique_name().map(|n| n.as_str()),
                    crate::PATH,
                    Some("org.reprise.SessionEnd"),
                    "Closing",
                    &(),
                )
                .await
                .unwrap_err();
            assert!(
                matches!(
                    zbus::fdo::Error::from(refused),
                    zbus::fdo::Error::AccessDenied(_)
                ),
                "only the compositor's process may say the session is closing"
            );
        });
    }

    #[test]
    fn a_logout_inhibitor_is_listed_with_the_process_of_the_app_its_request_names() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let (shared, _rx) = super::shared();
            let client = connect(&bus).await;
            let frontend = crate::Frontend::default();
            frontend.set(client.unique_name().map(|n| n.to_string()));
            let portal = zbus::connection::Builder::address(bus.1.as_str())
                .serve_at(
                    crate::PATH,
                    Inhibit {
                        shared: shared.clone(),
                        frontend: frontend.clone(),
                    },
                )
                .serve_at(
                    crate::PATH,
                    SessionEnd {
                        shared: shared.clone(),
                        compositor: std::process::id(),
                    },
                )
                .build()
                .await
                .unwrap();
            let _ = frontend.conn.set(portal.clone());
            let app = connect(&bus).await;
            let sender = app
                .unique_name()
                .unwrap()
                .trim_start_matches(':')
                .replace('.', "_");
            let request = format!("/org/freedesktop/portal/desktop/request/{sender}/t");
            let options = HashMap::from([("reason", Variant::from("Copying files"))]);
            let to = portal.unique_name().map(|n| n.as_str());
            client
                .call_method(
                    to,
                    crate::PATH,
                    Some("org.freedesktop.impl.portal.Inhibit"),
                    "Inhibit",
                    &(
                        ObjectPath::try_from(request.as_str()).unwrap(),
                        "reprise-explorer",
                        "",
                        FLAG_LOGOUT,
                        options,
                    ),
                )
                .await
                .unwrap();
            let held: Vec<(String, String, u32)> = connect(&bus)
                .await
                .call_method(
                    to,
                    crate::PATH,
                    Some("org.reprise.SessionEnd"),
                    "Query",
                    &(false,),
                )
                .await
                .unwrap()
                .body()
                .deserialize()
                .unwrap();
            let explorer = ("reprise-explorer", "Copying files", std::process::id());
            assert_eq!(
                held,
                [(explorer.0.to_string(), explorer.1.to_string(), explorer.2)]
            );
        });
    }

    #[test]
    fn holder_pid_is_zero_for_a_flatpak_and_the_pid_for_a_snap_or_host_program() {
        use super::{Placement, holder_pid};
        let flatpak = Placement::Flatpak {
            app_id: Some("org.example.App".into()),
        };
        let snap = Placement::Snap {
            app_id: Some("example_app".into()),
        };
        let host = Placement::Host { desktop_id: None };
        assert_eq!(
            holder_pid(Some((4242, flatpak))),
            0,
            "a Flatpak's bus proxy"
        );
        assert_eq!(holder_pid(Some((4242, snap))), 4242, "a snap");
        assert_eq!(holder_pid(Some((4242, host))), 4242, "a host program");
        assert_eq!(holder_pid(Some((4242, Placement::Unknown))), 0, "unplaced");
        assert_eq!(holder_pid(None), 0, "a sender the bus can't place");
    }

    #[test]
    fn the_first_session_end_query_answers_once_the_monitor_did_with_what_it_held_meanwhile() {
        let Some(bus) = bus() else {
            return;
        };
        let held = zbus::block_on(first_query(&bus, false));
        let running = "A program is still running".to_string();
        assert_eq!(
            held,
            [("reprise-terminal".to_string(), running, std::process::id())],
            "the hold made before the answer is listed"
        );
    }

    #[test]
    fn a_query_just_after_the_start_waits_for_a_monitor_made_again_meanwhile() {
        let Some(bus) = bus() else {
            return;
        };
        let held = zbus::block_on(first_query(&bus, true));
        assert_eq!(held.len(), 1, "the program's hold is listed: {held:?}");
    }

    /// A fresh portal's first `SessionEnd.Query(true)`, from the compositor, with one program's
    /// monitor made before it or, with `late`, while it waits: the program holds at query-end,
    /// then answers. What the query lists.
    async fn first_query(bus: &Bus, late: bool) -> Vec<(String, String, u32)> {
        use futures_lite::StreamExt;
        let (mut shared, _rx) = super::shared();
        let waits = Arc::get_mut(&mut shared).unwrap();
        waits.query_end_answer = std::time::Duration::from_secs(30);
        if late {
            waits.monitors_back = std::time::Duration::from_secs(2);
        }
        let app = connect(bus).await;
        let frontend = crate::Frontend::default();
        frontend.set(app.unique_name().map(|n| n.to_string()));
        let portal = zbus::connection::Builder::address(bus.1.as_str())
            .serve_at(
                crate::PATH,
                Inhibit {
                    shared: shared.clone(),
                    frontend: frontend.clone(),
                },
            )
            .serve_at(
                crate::PATH,
                SessionEnd {
                    shared: shared.clone(),
                    compositor: std::process::id(),
                },
            )
            .build()
            .await
            .unwrap();
        let _ = frontend.conn.set(portal.clone());
        let to = portal.unique_name().map(|n| n.as_str());
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.impl.portal.Inhibit")
            .member("StateChanged")
            .build()
            .unwrap();
        let mut states = zbus::MessageStream::for_match_rule(rule, &app, None)
            .await
            .unwrap();
        let iface = Some("org.freedesktop.impl.portal.Inhibit");
        let monitor = ObjectPath::try_from(MONITOR).unwrap();
        let create = || async {
            app.call_method(
                to,
                crate::PATH,
                iface,
                "CreateMonitor",
                &(
                    ObjectPath::try_from("/org/freedesktop/portal/desktop/request/1_1/r").unwrap(),
                    &monitor,
                    "reprise-terminal",
                    "",
                ),
            )
            .await
            .unwrap();
        };
        if !late {
            create().await;
        }
        let query = async {
            let reply = connect(bus)
                .await
                .call_method(
                    to,
                    crate::PATH,
                    Some("org.reprise.SessionEnd"),
                    "Query",
                    &(true,),
                )
                .await
                .unwrap();
            reply
                .body()
                .deserialize::<Vec<(String, String, u32)>>()
                .unwrap()
        };
        let answer = async {
            if late {
                async_io::Timer::after(std::time::Duration::from_millis(100)).await;
                create().await;
            }
            while let Some(Ok(m)) = states.next().await {
                type Body = (OwnedObjectPath, HashMap<String, zbus::OwnedVariant>);
                let (_, state): Body = m.body().deserialize().unwrap();
                if u32::try_from(state["session-state"].clone()).unwrap() == SESSION_QUERY_END {
                    break;
                }
            }
            let sender = app
                .unique_name()
                .unwrap()
                .trim_start_matches(':')
                .replace('.', "_");
            let request = format!("/org/freedesktop/portal/desktop/request/{sender}/t");
            let request = ObjectPath::try_from(request).unwrap();
            let options = HashMap::from([("reason", Variant::from("A program is still running"))]);
            let body = (request, "reprise-terminal", "", FLAG_LOGOUT, options);
            app.call_method(to, crate::PATH, iface, "Inhibit", &body)
                .await
                .unwrap();
            app.call_method(to, crate::PATH, iface, "QueryEndResponse", &(&monitor,))
                .await
                .unwrap();
        };
        let (held, ()) = futures_lite::future::zip(query, answer).await;
        held
    }

    #[test]
    fn a_monitor_first_hears_locked_before_any_reading() {
        use futures_lite::StreamExt;
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let (shared, _rx) = super::shared();
            let client = connect(&bus).await;
            client.request_name(crate::FRONTEND).await.unwrap();
            let frontend = crate::Frontend::default();
            frontend.set(client.unique_name().map(|n| n.to_string()));
            let portal = zbus::connection::Builder::address(bus.1.as_str())
                .serve_at(
                    crate::PATH,
                    Inhibit {
                        shared: shared.clone(),
                        frontend: frontend.clone(),
                    },
                )
                .build()
                .await
                .unwrap();
            let _ = frontend.conn.set(portal.clone());
            let mut states = zbus::MessageStream::for_match_rule(
                zbus::MatchRule::builder()
                    .msg_type(zbus::message::Type::Signal)
                    .interface("org.freedesktop.impl.portal.Inhibit")
                    .member("StateChanged")
                    .build()
                    .unwrap(),
                &client,
                None,
            )
            .await
            .unwrap();
            let session = "/org/freedesktop/portal/desktop/session/1_1/m";
            let monitor = |caller: zbus::Connection| {
                let dest = portal.unique_name().unwrap().to_string();
                async move {
                    caller
                        .call_method(
                            Some(dest.as_str()),
                            crate::PATH,
                            Some("org.freedesktop.impl.portal.Inhibit"),
                            "CreateMonitor",
                            &(
                                ObjectPath::try_from(
                                    "/org/freedesktop/portal/desktop/request/1_1/r",
                                )
                                .unwrap(),
                                ObjectPath::try_from(session).unwrap(),
                                "org.example.App",
                                "",
                            ),
                        )
                        .await
                }
            };
            let stranger = zbus::connection::Builder::address(bus.1.as_str())
                .build()
                .await
                .unwrap();
            let refused = monitor(stranger).await.unwrap_err();
            assert!(
                matches!(
                    zbus::fdo::Error::from(refused),
                    zbus::fdo::Error::AccessDenied(_)
                ),
                "a peer other than the frontend is refused"
            );
            assert!(shared.monitors.lock().unwrap().is_empty());
            let reply = client
                .call_method(
                    Some(portal.unique_name().unwrap().as_str()),
                    crate::PATH,
                    Some("org.freedesktop.impl.portal.Inhibit"),
                    "CreateMonitor",
                    &(
                        ObjectPath::try_from("/org/freedesktop/portal/desktop/request/1_1/r")
                            .unwrap(),
                        ObjectPath::try_from(session).unwrap(),
                        "org.example.App",
                        "",
                    ),
                )
                .await
                .unwrap();
            assert_eq!(reply.body().deserialize::<u32>().unwrap(), 0);
            let m = states.next().await.unwrap().unwrap();
            let (path, state): (OwnedObjectPath, HashMap<String, zbus::OwnedVariant>) =
                m.body().deserialize().unwrap();
            assert_eq!(path.as_str(), session);
            assert_eq!(
                bool::try_from(state["screensaver-active"].clone()),
                Ok(true),
                "a lock not yet read reads as locked"
            );
            assert_eq!(u32::try_from(state["session-state"].clone()), Ok(1));
        });
    }
}
