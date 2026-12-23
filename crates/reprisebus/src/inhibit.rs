//! A program holding off log off through the Inhibit portal (`org.freedesktop.portal.Inhibit`'s
//! Logout flag) while it says why, as a file manager does while a copy runs, or only when a session
//! end asks through a monitor's query-end ([`on_query_end`]).

use crate::mutex::lock;
use crate::portal::{self, PORTAL, REQUEST};
use futures_util::FutureExt;
use futures_util::future::ready;
use futures_util::stream::{BoxStream, SelectAll, StreamExt};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;
use zbus::zvariant::OwnedVariant;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, Variant};

const INHIBIT: &str = "org.freedesktop.portal.Inhibit";
const SESSION: &str = "org.freedesktop.portal.Session";
const FLAG_LOGOUT: u32 = 1;
/// A monitor's `session-state` while the session is about to end.
const SESSION_QUERY_END: u32 = 2;
/// How often the reason is asked again while the session end is still asking.
const RECHECK: Duration = Duration::from_secs(1);
/// How long an Inhibit's Response is waited for.
const ANSWER: Duration = Duration::from_secs(25);
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_LAST: Duration = Duration::from_secs(60);

/// What [`follow`] is asked: hold for a reason or for none, or take the held reason again from a
/// portal that restarted.
enum Want {
    Hold(Option<String>),
    Again,
}

/// Hold off log off because of `reason` (one inhibitor per process, its reason the latest asked
/// for), or let it go with None. Sent from a thread of its own, so the caller never waits. The
/// hold is taken again each time the portal restarts.
pub fn hold_logout(reason: Option<&str>) {
    static WORKER: Mutex<Option<Sender<Want>>> = Mutex::new(None);
    let mut worker = lock(&WORKER);
    let mut want = Want::Hold(reason.map(String::from));
    if let Some(tx) = worker.as_ref() {
        match tx.send(want) {
            Ok(()) => return,
            Err(e) => want = e.0,
        }
    }
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("logout-inhibit".into())
        .spawn(move || follow(rx, crate::session));
    if let Err(e) = spawned {
        log::warn!("logout inhibitor: no thread: {e}");
        return;
    }
    let again = tx.clone();
    let watch = std::thread::Builder::new()
        .name("logout-inhibit-restarts".into())
        .spawn(move || tell_restarts(&again));
    if let Err(e) = watch {
        log::warn!("logout inhibitor: no thread for portal restarts: {e}");
    }
    let _ = tx.send(want);
    *worker = Some(tx);
}

/// Send [`Want::Again`] for each portal restart until the bus closes or [`follow`] is gone.
fn tell_restarts(tx: &Sender<Want>) {
    let restarts = crate::session().and_then(|c| crate::wait(portal_restarts(&c)));
    match restarts {
        Ok(r) => {
            for () in crate::blocking_iter(r) {
                if tx.send(Want::Again).is_err() {
                    return;
                }
            }
        }
        Err(e) => log::info!("logout inhibitor: cannot follow portal restarts: {e}"),
    }
}

/// Each time the portal or its Reprise backend gets a new owner, as a restart gives it: an
/// inhibitor or a monitor lives in the process that took it and goes with it.
async fn portal_restarts(conn: &Connection) -> zbus::Result<BoxStream<'static, ()>> {
    let mut all = SelectAll::new();
    for name in [PORTAL, portal::BACKEND] {
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(crate::DBUS)
            .path(crate::DBUS_PATH)
            .interface(crate::DBUS)
            .member("NameOwnerChanged")
            .add_arg(name)
            .build()?;
        let changes = MessageStream::for_match_rule(rule, conn, None).await?;
        let owned = changes.filter_map(move |m| {
            let new = m.ok().and_then(|m| crate::owner_item(m, name));
            ready(matches!(new, Some(crate::Item::Owner(Some(_)))).then_some(()))
        });
        all.push(owned.boxed());
    }
    Ok(all.boxed())
}

/// Holds what the latest message asks for: a reason that changes takes the new inhibitor before
/// the old one goes, so log off is never let through between them. A reason the portal would not
/// hold is asked for again on its next restart.
fn follow(rx: Receiver<Want>, bus: impl Fn() -> zbus::Result<Connection>) {
    let mut wanted: Option<String> = None;
    let mut held: Option<(String, OwnedObjectPath)> = None;
    while let Ok(first) = rx.recv() {
        let mut again = false;
        for m in std::iter::once(first).chain(rx.try_iter()) {
            match m {
                Want::Hold(why) => wanted = why,
                Want::Again => again = true,
            }
        }
        if !again && held.as_ref().map(|(why, _)| why) == wanted.as_ref() {
            continue;
        }
        let old = held.take();
        let mut taken = false;
        if let Some(why) = &wanted {
            match bus()
                .map_err(portal::Error::from)
                .and_then(|c| inhibit(&c, why))
            {
                Ok(handle) => {
                    held = Some((why.clone(), handle));
                    taken = true;
                }
                Err(e) => log::info!("logout inhibitor {why:?}: {e}"),
            }
        }
        // A restart took the old inhibitor with it; otherwise it holds until one replaces it.
        let close_old = taken || wanted.is_none() || again;
        match old {
            Some(old) if !close_old => held = Some(old),
            Some((_, handle)) => {
                if let Err(e) = bus().and_then(|conn| close(&conn, &handle)) {
                    log::info!("logout inhibitor {}: close: {e}", handle.as_str());
                }
            }
            None => {}
        }
    }
}

/// The handle of a logout inhibitor for `reason`, returned once the portal's Response says the
/// backend holds it: xdg-desktop-portal hands out the handle before its backend has the request,
/// and a Close sent before then fails and leaves the inhibitor held. With no Response
/// within [`ANSWER`] the handle counts as held, so its Close is still sent.
fn inhibit(conn: &Connection, reason: &str) -> Result<OwnedObjectPath, portal::Error> {
    crate::wait(async {
        let asked = portal::ask(conn, INHIBIT, "Inhibit", |mut options| {
            options.insert("reason", Variant::from(reason.to_string()));
            ("", FLAG_LOGOUT, options)
        })
        .await?;
        let handle: OwnedObjectPath = asked.reply.body().deserialize()?;
        match asked.answer::<portal::Ignored>(Some(ANSWER)).await {
            Ok(_) => Ok(handle),
            Err(portal::Error::NoAnswer(wait)) => {
                log::info!(
                    "logout inhibitor {}: no answer in {wait:?}",
                    handle.as_str()
                );
                Ok(handle)
            }
            Err(e) => Err(e),
        }
    })
}

fn close(conn: &Connection, handle: &OwnedObjectPath) -> zbus::Result<()> {
    crate::wait(conn.call_method(Some(PORTAL), handle.as_str(), Some(REQUEST), "Close", &()))?;
    Ok(())
}

/// Answer a session end's query-end through an Inhibit monitor, on a thread of its own: when the
/// session starts to end, hold off log off for `reason()` if it gives one, then answer; follow it
/// ([`RECHECK`]) while the session end goes on asking, and let go once it closes the programs or
/// is called off. `reason` runs on that thread, so it reads what it needs itself.
pub fn on_query_end(reason: impl Fn() -> Option<String> + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("query-end".into())
        .spawn(move || match crate::session() {
            Ok(c) => follow_query_end(&c, reason),
            Err(e) => log::info!("query-end monitor: {e}"),
        });
    if let Err(e) = spawned {
        log::warn!("query-end monitor: no thread: {e}");
    }
}

/// Why [`monitor`] stopped following its session.
#[derive(Debug, PartialEq)]
enum Stopped {
    Closed,
    /// The portal or its backend restarted, and the monitor went with it.
    Restarted,
}

/// Follow the session's state through a monitor session, and through a new one each time the
/// portal restarts, until the bus closes. A monitor the portal won't make is asked for again on
/// its restart or after [`RETRY_FIRST`], doubling up to [`RETRY_LAST`]; with no portal to ask,
/// only on its start.
fn follow_query_end(conn: &Connection, reason: impl Fn() -> Option<String>) {
    // Followed before the first monitor is made, so a restart meanwhile is seen.
    let mut restarts = match crate::wait(portal_restarts(conn)) {
        Ok(r) => r,
        Err(e) => {
            log::info!("query-end monitor: cannot follow portal restarts: {e}");
            return;
        }
    };
    let mut retry = RETRY_FIRST;
    loop {
        // A start gives both names a new owner; the monitor follows the owner it finds, so
        // the restarts heard before it would only make it again.
        while let Some(restart) = restarts.next().now_or_never() {
            if restart.is_none() {
                return;
            }
        }
        match monitor(conn, &reason, &mut restarts) {
            Ok(Stopped::Closed) => return,
            Ok(Stopped::Restarted) => {
                log::info!("query-end monitor: the portal restarted");
                retry = RETRY_FIRST;
            }
            // The portal's next owner is a restart, so only waiting for it helps.
            Err(e) if no_owner(&e) => {
                log::info!("query-end monitor: {e}; again once the portal starts");
                if crate::wait(restarts.next()).is_none() {
                    return;
                }
            }
            Err(e) => {
                log::info!("query-end monitor: {e}; again within {retry:?}");
                let open = crate::wait(futures_lite::future::or(
                    async { restarts.next().await.is_some() },
                    async {
                        async_io::Timer::after(retry).await;
                        true
                    },
                ));
                if !open {
                    return;
                }
                retry = (retry * 2).min(RETRY_LAST);
            }
        }
    }
}

/// Whether `e` says the portal has no owner and none could be started: not installed, or a
/// start that failed.
fn no_owner(e: &portal::Error) -> bool {
    use zbus::fdo::Error as Fdo;
    matches!(e, portal::Error::Bus(zbus::Error::FDO(f))
        if matches!(**f, Fdo::NameHasNoOwner(_) | Fdo::ServiceUnknown(_)))
}

/// What [`monitor`] woke for.
enum Next {
    State(Option<zbus::Result<zbus::Message>>),
    Recheck,
    /// Whether the portal restarted, or else the bus closed.
    Restart(bool),
}

/// Follow the session's state through a monitor session until the bus closes or `restarts` says
/// the portal restarted.
fn monitor(
    conn: &Connection,
    reason: impl Fn() -> Option<String>,
    restarts: &mut BoxStream<'static, ()>,
) -> Result<Stopped, portal::Error> {
    let token = portal::token();
    let unique = conn.unique_name().map(|n| n.as_str()).unwrap_or_default();
    let session = OwnedObjectPath::try_from(portal::session_path(unique, &token))?;
    let states = crate::wait(async {
        let owner = portal::owner(conn).await?;
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(owner.as_str())
            .interface(INHIBIT)
            .member("StateChanged")
            .path(portal::PORTAL_PATH)
            .build()?;
        let states = MessageStream::for_match_rule(rule, conn, None).await?;
        let _: portal::Ignored = portal::request(
            conn,
            INHIBIT,
            "CreateMonitor",
            Some(ANSWER),
            |mut options| {
                options.insert("session_handle_token", Variant::from(token.clone()));
                ("", options)
            },
        )
        .await?;
        Ok::<_, portal::Error>(states)
    })?;
    let mut states = states;
    let mut hold = Hold { conn, held: None };
    let mut ending = false;
    // Kept across signals, so a stream of them does not put the recheck off.
    let mut recheck = std::time::Instant::now();
    loop {
        let next = crate::wait(futures_lite::future::or(
            futures_lite::future::or(async { Next::State(states.next().await) }, async {
                match ending {
                    true => async_io::Timer::at(recheck).await,
                    false => std::future::pending().await,
                };
                Next::Recheck
            }),
            async { Next::Restart(restarts.next().await.is_some()) },
        ));
        let msg = match next {
            Next::State(Some(msg)) => msg?,
            Next::State(None) | Next::Restart(false) => return Ok(Stopped::Closed),
            Next::Restart(true) => {
                // The portal that did not restart would still tell this session of a query-end
                // nothing answers.
                let closed =
                    conn.call_method(Some(PORTAL), session.as_str(), Some(SESSION), "Close", &());
                if let Err(e) = crate::wait(closed) {
                    log::info!("query-end monitor: close {}: {e}", session.as_str());
                }
                return Ok(Stopped::Restarted);
            }
            Next::Recheck => {
                recheck = std::time::Instant::now() + RECHECK;
                hold.follow(reason());
                continue;
            }
        };
        type Body = (OwnedObjectPath, HashMap<String, OwnedVariant>);
        let (path, state) = match msg.body().deserialize::<Body>() {
            Ok(b) => b,
            Err(e) => {
                log::info!("query-end monitor: {e}");
                continue;
            }
        };
        if path != session {
            continue;
        }
        let now = (state.get("session-state"))
            .and_then(|v| u32::try_from(v.try_clone().ok()?).ok())
            == Some(SESSION_QUERY_END);
        if !now {
            hold.follow(None);
        } else if !ending {
            hold.follow(reason());
            recheck = std::time::Instant::now() + RECHECK;
        }
        ending = now;
        if now {
            let body = (&session,);
            let answered = conn.call_method(
                Some(PORTAL),
                portal::PORTAL_PATH,
                Some(INHIBIT),
                "QueryEndResponse",
                &body,
            );
            if let Err(e) = crate::wait(answered) {
                log::info!("query-end monitor: answer: {e}");
            }
        }
    }
}

/// A query-end hold, let go when dropped, so no way out of [`monitor`] leaves it held.
struct Hold<'a> {
    conn: &'a Connection,
    held: Option<(String, OwnedObjectPath)>,
}

impl Hold<'_> {
    /// Hold for `why`, or let go with None. The hold for a new reason is taken before the old one
    /// goes, so the session end never finds the program without one.
    fn follow(&mut self, why: Option<String>) {
        if why.as_ref() == self.held.as_ref().map(|(w, _)| w) {
            return;
        }
        let new = match why {
            None => None,
            Some(why) => match inhibit(self.conn, &why) {
                Ok(h) => Some((why, h)),
                Err(e) => {
                    // The reason may quote an unsaved text.
                    log::info!("query-end monitor: hold: {e}");
                    return;
                }
            },
        };
        if let Some((_, old)) = std::mem::replace(&mut self.held, new) {
            close(self.conn, &old).unwrap_or_else(|e| log::info!("query-end monitor: let go: {e}"));
        }
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.follow(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::PORTAL_PATH;
    use crate::testbus::{Bus, CEILING, bus, bus_with_no_services, connect, told_no_owner, until};
    use std::collections::HashMap;
    use std::sync::Arc;
    use zbus::zvariant::OwnedVariant;

    type Heard = Arc<Mutex<Vec<String>>>;
    /// The request handles the frontend gave out, in turn.
    type Handles = Arc<Mutex<Vec<String>>>;
    /// While set, a monitor session's Close waits before it answers.
    type Gate = Arc<std::sync::atomic::AtomicBool>;

    /// When the frontend's Response comes: ahead of its method reply, or once the test serves the
    /// Request the way a backend does after a slow Inhibit.
    #[derive(Clone, Copy, Debug)]
    enum Answer {
        BeforeReply,
        Later,
        /// As `BeforeReply`, and every `QueryEndResponse` fails.
        RefuseQueryEnd,
        /// Every `Inhibit` fails, as from a frontend whose backend is gone.
        RefuseInhibit,
    }

    /// The frontend's Inhibit. Its Request objects stand in for the backend's: a Close that
    /// reaches one before it is served gets UnknownObject, as xdg-desktop-portal passes on.
    struct FakeInhibit(Heard, Answer, Handles, Gate);

    #[zbus::interface(name = "org.freedesktop.portal.Inhibit")]
    impl FakeInhibit {
        async fn inhibit(
            &self,
            window: String,
            flags: u32,
            options: HashMap<String, OwnedVariant>,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
            #[zbus(connection)] conn: &Connection,
        ) -> zbus::fdo::Result<OwnedObjectPath> {
            let reason = String::try_from(options["reason"].try_clone().unwrap()).unwrap();
            if let Answer::RefuseInhibit = self.1 {
                lock(&self.0).push(format!("refused {reason}"));
                return Err(zbus::fdo::Error::Failed("no backend".into()));
            }
            let token = String::try_from(options["handle_token"].try_clone().unwrap()).unwrap();
            let handle = portal::request_path(hdr.sender().unwrap(), &token);
            lock(&self.2).push(handle.clone());
            let n = {
                let mut heard = lock(&self.0);
                heard.push(format!("inhibit {window:?} {flags} {reason}"));
                heard.iter().filter(|h| h.starts_with("inhibit")).count() - 1
            };
            if let Answer::BeforeReply | Answer::RefuseQueryEnd = self.1 {
                hold(conn, &handle, &self.0, n).await;
            }
            Ok(OwnedObjectPath::try_from(handle).unwrap())
        }

        /// Hands out the monitor session's handle with the request handles, then answers.
        async fn create_monitor(
            &self,
            _window: String,
            options: HashMap<String, OwnedVariant>,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
            #[zbus(connection)] conn: &Connection,
        ) -> OwnedObjectPath {
            let opt = |k: &str| String::try_from(options[k].try_clone().unwrap()).unwrap();
            let sender = hdr.sender().unwrap();
            let handle = portal::request_path(sender, &opt("handle_token"));
            let session = portal::session_path(sender, &opt("session_handle_token"));
            let fake = FakeSession(self.0.clone(), self.3.clone());
            crate::testbus::serve(conn, session.as_str(), fake).await;
            lock(&self.2).push(session);
            lock(&self.0).push("monitor".into());
            let results: HashMap<&str, Variant<'_>> = HashMap::new();
            (conn.emit_signal(
                None::<&str>,
                handle.as_str(),
                REQUEST,
                "Response",
                &(0u32, results),
            ))
            .await
            .unwrap();
            OwnedObjectPath::try_from(handle).unwrap()
        }

        fn query_end_response(&self, session: OwnedObjectPath) -> zbus::fdo::Result<()> {
            assert!(
                lock(&self.2).iter().any(|h| h == session.as_str()),
                "a monitor's own session"
            );
            if let Answer::RefuseQueryEnd = self.1 {
                lock(&self.0).push("refused".into());
                return Err(zbus::fdo::Error::Failed("Invalid session".into()));
            }
            lock(&self.0).push("answered".into());
            Ok(())
        }
    }

    /// The backend takes inhibitor `n` at `handle`: its Request is served, then the Response sent.
    async fn hold(conn: &Connection, handle: &str, heard: &Heard, n: usize) {
        crate::testbus::serve(conn, handle, FakeRequest(heard.clone(), n)).await;
        let results: HashMap<&str, Variant<'_>> = HashMap::new();
        (conn.emit_signal(None::<&str>, handle, REQUEST, "Response", &(0u32, results)))
            .await
            .unwrap();
    }

    struct FakeSession(Heard, Gate);

    #[zbus::interface(name = "org.freedesktop.portal.Session")]
    impl FakeSession {
        async fn close(&self) {
            while self.1.load(std::sync::atomic::Ordering::SeqCst) {
                async_io::Timer::after(Duration::from_millis(10)).await;
            }
            lock(&self.0).push("close session".into());
        }
    }

    struct FakeRequest(Heard, usize);

    #[zbus::interface(name = "org.freedesktop.portal.Request")]
    impl FakeRequest {
        fn close(&self) {
            lock(&self.0).push(format!("close {}", self.1));
        }
    }

    /// A frontend on a bus of its own answering as `answer` says, and a client connection to it.
    fn frontend(answer: Answer, heard: &Heard, handles: &Handles) -> (Bus, Connection, Connection) {
        let bus = bus().expect("a dbus-daemon");
        let portal = serve_frontend(&bus, answer, heard, handles, &Gate::default());
        let client = zbus::block_on(connect(&bus.1));
        (bus, portal, client)
    }

    /// A frontend on `bus` answering as `answer` says, owning the portal's name.
    fn serve_frontend(
        bus: &Bus,
        answer: Answer,
        heard: &Heard,
        handles: &Handles,
        gate: &Gate,
    ) -> Connection {
        zbus::block_on(async {
            let c = connect(&bus.1).await;
            let fake = FakeInhibit(heard.clone(), answer, handles.clone(), gate.clone());
            crate::testbus::serve(&c, PORTAL_PATH, fake).await;
            c.request_name(PORTAL).await.unwrap();
            c
        })
    }

    fn says(heard: &Heard, want: &[&str]) {
        until(&format!("the portal hears {want:?}"), || {
            *lock(heard) == want
        });
    }

    #[test]
    fn a_new_reason_is_held_before_the_old_goes_and_none_lets_go() {
        if bus().is_none() {
            return;
        }
        let heard = Heard::default();
        let (_bus, portal, client) = frontend(Answer::BeforeReply, &heard, &Handles::default());
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || follow(rx, move || Ok(client.clone())));
        tx.send(Want::Hold(Some("Copying files".into()))).unwrap();
        says(&heard, &["inhibit \"\" 1 Copying files"]);
        tx.send(Want::Hold(Some("Copying files".into()))).unwrap();
        tx.send(Want::Hold(Some("Deleting files".into()))).unwrap();
        says(
            &heard,
            &[
                "inhibit \"\" 1 Copying files",
                "inhibit \"\" 1 Deleting files",
                "close 0",
            ],
        );
        tx.send(Want::Hold(None)).unwrap();
        drop(tx);
        worker.join().unwrap();
        says(
            &heard,
            &[
                "inhibit \"\" 1 Copying files",
                "inhibit \"\" 1 Deleting files",
                "close 0",
                "close 1",
            ],
        );
        drop(portal);
    }

    #[test]
    fn a_close_right_after_the_ask_lets_go_whichever_answer_comes_first() {
        if bus().is_none() {
            return;
        }
        for answer in [Answer::BeforeReply, Answer::Later] {
            let (heard, handles) = (Heard::default(), Handles::default());
            let (_bus, portal, client) = frontend(answer, &heard, &handles);
            let (tx, rx) = mpsc::channel();
            let worker = std::thread::spawn(move || follow(rx, move || Ok(client.clone())));
            tx.send(Want::Hold(Some("Copying files".into()))).unwrap();
            until("the portal hears the ask", || !lock(&handles).is_empty());
            tx.send(Want::Hold(None)).unwrap();
            drop(tx);
            if let Answer::Later = answer {
                // Long enough for a Close sent at once to reach the unserved Request.
                std::thread::sleep(Duration::from_millis(300));
                let handle = lock(&handles)[0].clone();
                zbus::block_on(hold(&portal, &handle, &heard, 0));
            }
            worker.join().unwrap();
            says(&heard, &["inhibit \"\" 1 Copying files", "close 0"]);
        }
    }

    #[test]
    fn a_query_end_hold_comes_before_the_answer_and_follows_the_reason_while_the_end_asks() {
        if bus().is_none() {
            return;
        }
        let (heard, handles) = (Heard::default(), Handles::default());
        let (_bus, portal, client) = frontend(Answer::BeforeReply, &heard, &handles);
        let why = Arc::new(Mutex::new(Some("Running")));
        let reason = why.clone();
        std::thread::spawn(move || {
            follow_query_end(&client, || lock(&reason).map(String::from));
        });
        says(&heard, &["monitor"]);
        let session = lock(&handles)[0].clone();
        let state = |s: u32| {
            let body = (
                OwnedObjectPath::try_from(session.as_str()).unwrap(),
                HashMap::from([("session-state", Variant::from(s))]),
            );
            zbus::block_on(portal.emit_signal(
                None::<&str>,
                PORTAL_PATH,
                INHIBIT,
                "StateChanged",
                &body,
            ))
            .unwrap();
        };
        let held = ["monitor", "inhibit \"\" 1 Running", "answered"];
        state(1);
        state(SESSION_QUERY_END);
        says(&heard, &held);
        *lock(&why) = None;
        let mut all = held.to_vec();
        let mut then = |more: &[&'static str]| {
            all.extend(more);
            says(&heard, &all);
        };
        then(&["close 0"]);
        *lock(&why) = Some("Burning");
        then(&["inhibit \"\" 1 Burning"]);
        *lock(&why) = Some("Copying");
        then(&["inhibit \"\" 1 Copying", "close 1"]);
        state(1);
        then(&["close 2"]);
        state(SESSION_QUERY_END);
        then(&["inhibit \"\" 1 Copying", "answered"]);
        state(1);
        then(&["close 3"]);
    }

    #[test]
    fn a_refused_query_end_answer_keeps_the_monitor_and_its_hold_still_goes_once_idle() {
        use std::sync::atomic::{AtomicBool, Ordering};
        if bus().is_none() {
            return;
        }
        let (heard, handles) = (Heard::default(), Handles::default());
        let (_bus, portal, client) = frontend(Answer::RefuseQueryEnd, &heard, &handles);
        let busy = Arc::new(AtomicBool::new(true));
        let reason = busy.clone();
        let worker = std::thread::spawn(move || {
            follow_query_end(&client, || {
                reason.load(Ordering::SeqCst).then(|| "Running".into())
            })
        });
        says(&heard, &["monitor"]);
        let session = OwnedObjectPath::try_from(lock(&handles)[0].as_str()).unwrap();
        let query_end = (
            &session,
            HashMap::from([("session-state", Variant::from(2u32))]),
        );
        let emit = |body: &(&OwnedObjectPath, HashMap<&str, Variant<'_>>)| {
            zbus::block_on(portal.emit_signal(
                None::<&str>,
                PORTAL_PATH,
                INHIBIT,
                "StateChanged",
                body,
            ))
            .unwrap();
        };
        emit(&query_end);
        says(&heard, &["monitor", "inhibit \"\" 1 Running", "refused"]);
        assert!(!worker.is_finished(), "the monitor follows on");
        busy.store(false, Ordering::SeqCst);
        says(
            &heard,
            &["monitor", "inhibit \"\" 1 Running", "refused", "close 0"],
        );
    }

    #[test]
    fn a_held_reason_is_taken_again_from_a_restarted_portal() {
        if bus().is_none() {
            return;
        }
        let heard = Heard::default();
        let (_bus, portal, client) = frontend(Answer::BeforeReply, &heard, &Handles::default());
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || follow(rx, move || Ok(client.clone())));
        tx.send(Want::Again).unwrap();
        tx.send(Want::Hold(Some("Copying files".into()))).unwrap();
        let copying = "inhibit \"\" 1 Copying files";
        says(&heard, &[copying]);
        tx.send(Want::Again).unwrap();
        says(&heard, &[copying, copying, "close 0"]);
        tx.send(Want::Hold(None)).unwrap();
        drop(tx);
        worker.join().unwrap();
        says(&heard, &[copying, copying, "close 0", "close 1"]);
        drop(portal);
    }

    #[test]
    fn a_refused_query_end_hold_logs_no_word_of_the_unsaved_text() {
        if bus().is_none() {
            return;
        }
        crate::testbus::logged();
        let (heard, handles) = (Heard::default(), Handles::default());
        let (_bus, _portal, conn) = frontend(Answer::RefuseInhibit, &heard, &handles);
        let mut hold = Hold {
            conn: &conn,
            held: None,
        };
        hold.follow(Some("Not saved: \"Dear diary\"".into()));
        let logged = crate::testbus::logged();
        let said = |s: &str| logged.iter().any(|l| l.contains(s));
        assert!(said("query-end monitor: hold: "), "{logged:?}");
        assert!(!said("Dear diary"), "{logged:?}");
    }

    #[test]
    fn a_reason_the_portal_refused_is_held_once_it_restarts() {
        if bus().is_none() {
            return;
        }
        let (heard, handles) = (Heard::default(), Handles::default());
        let (bus, down, client) = frontend(Answer::RefuseInhibit, &heard, &handles);
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || follow(rx, move || Ok(client.clone())));
        tx.send(Want::Hold(Some("Copying files".into()))).unwrap();
        let refused = "refused Copying files";
        says(&heard, &[refused]);
        zbus::block_on(down.release_name(PORTAL)).unwrap();
        let _up = serve_frontend(
            &bus,
            Answer::BeforeReply,
            &heard,
            &handles,
            &Gate::default(),
        );
        tx.send(Want::Again).unwrap();
        let held = "inhibit \"\" 1 Copying files";
        says(&heard, &[refused, held]);
        tx.send(Want::Hold(None)).unwrap();
        drop(tx);
        worker.join().unwrap();
        says(&heard, &[refused, held, "close 0"]);
    }

    #[test]
    fn a_restarted_backend_gets_a_new_monitor_that_holds_at_query_end() {
        if bus().is_none() {
            return;
        }
        let (heard, handles) = (Heard::default(), Handles::default());
        let (bus, portal, client) = frontend(Answer::BeforeReply, &heard, &handles);
        let backend = || {
            zbus::block_on(async {
                let c = connect(&bus.1).await;
                c.request_name(portal::BACKEND).await.unwrap();
                c
            })
        };
        let old = backend();
        std::thread::spawn(move || follow_query_end(&client, || Some("Unsaved text".into())));
        says(&heard, &["monitor"]);
        drop(old);
        let _new = backend();
        says(&heard, &["monitor", "close session", "monitor"]);
        let session = OwnedObjectPath::try_from(lock(&handles)[1].as_str()).unwrap();
        let query_end = (
            &session,
            HashMap::from([("session-state", Variant::from(SESSION_QUERY_END))]),
        );
        zbus::block_on(portal.emit_signal(
            None::<&str>,
            PORTAL_PATH,
            INHIBIT,
            "StateChanged",
            &query_end,
        ))
        .unwrap();
        says(
            &heard,
            &[
                "monitor",
                "close session",
                "monitor",
                "inhibit \"\" 1 Unsaved text",
                "answered",
            ],
        );
    }

    /// Sends `portal`'s query-end to the monitor session at `handles[n]`.
    fn query_end(portal: &Connection, handles: &Handles, n: usize) {
        let session = OwnedObjectPath::try_from(lock(handles)[n].as_str()).unwrap();
        let body = (
            &session,
            HashMap::from([("session-state", Variant::from(SESSION_QUERY_END))]),
        );
        zbus::block_on(portal.emit_signal(
            None::<&str>,
            PORTAL_PATH,
            INHIBIT,
            "StateChanged",
            &body,
        ))
        .unwrap();
    }

    #[test]
    fn restarts_heard_while_the_old_monitor_closes_make_one_new_monitor() {
        use std::sync::atomic::Ordering;
        let Some(bus) = bus() else {
            return;
        };
        let (heard, handles, gate) = (Heard::default(), Handles::default(), Gate::default());
        let portal = serve_frontend(&bus, Answer::BeforeReply, &heard, &handles, &gate);
        let client = zbus::block_on(connect(&bus.1));
        let backend = || {
            zbus::block_on(async {
                let c = connect(&bus.1).await;
                c.request_name(portal::BACKEND).await.unwrap();
                c
            })
        };
        // Released before the next takes it, so the bus orders each owner change before the next.
        let leave = |c: Connection| {
            zbus::block_on(c.release_name(portal::BACKEND)).unwrap();
        };
        let first = backend();
        std::thread::spawn(move || follow_query_end(&client, || Some("Unsaved text".into())));
        says(&heard, &["monitor"]);
        gate.store(true, Ordering::SeqCst);
        leave(first);
        let second = backend();
        leave(second);
        let _third = backend();
        gate.store(false, Ordering::SeqCst);
        says(&heard, &["monitor", "close session", "monitor"]);
        query_end(&portal, &handles, 1);
        says(
            &heard,
            &[
                "monitor",
                "close session",
                "monitor",
                "inhibit \"\" 1 Unsaved text",
                "answered",
            ],
        );
    }

    #[test]
    fn a_restarted_frontend_gets_a_new_monitor_that_holds_at_query_end() {
        let Some(bus) = bus() else {
            return;
        };
        let (heard, handles, gate) = (Heard::default(), Handles::default(), Gate::default());
        let old = serve_frontend(&bus, Answer::BeforeReply, &heard, &handles, &gate);
        let client = zbus::block_on(connect(&bus.1));
        std::thread::spawn(move || follow_query_end(&client, || Some("Unsaved text".into())));
        says(&heard, &["monitor"]);
        zbus::block_on(old.release_name(PORTAL)).unwrap();
        let new = serve_frontend(&bus, Answer::BeforeReply, &heard, &handles, &gate);
        // The old session's Close reaches the new frontend, which never had it.
        says(&heard, &["monitor", "monitor"]);
        query_end(&old, &handles, 1);
        query_end(&new, &handles, 1);
        says(
            &heard,
            &[
                "monitor",
                "monitor",
                "inhibit \"\" 1 Unsaved text",
                "answered",
            ],
        );
    }

    #[test]
    fn a_portal_that_starts_after_the_program_gets_a_monitor_that_holds_at_query_end() {
        let Some(bus) = bus_with_no_services() else {
            return;
        };
        let (heard, handles) = (Heard::default(), Handles::default());
        let client = zbus::block_on(connect(&bus.1));
        let told = told_no_owner(&bus.1);
        std::thread::spawn(move || follow_query_end(&client, || Some("Unsaved text".into())));
        told.recv_timeout(CEILING)
            .expect("the first ask finds no portal");
        let portal = serve_frontend(
            &bus,
            Answer::BeforeReply,
            &heard,
            &handles,
            &Gate::default(),
        );
        until("a monitor holds at query-end", || {
            let made = lock(&handles).len();
            if made > 0 {
                query_end(&portal, &handles, made - 1);
            }
            lock(&heard).iter().any(|h| h == "answered")
        });
        assert!(lock(&heard).contains(&"inhibit \"\" 1 Unsaved text".to_string()));
    }
}
