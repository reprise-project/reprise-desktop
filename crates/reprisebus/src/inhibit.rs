//! A program holding off log off through the Inhibit portal (`org.freedesktop.portal.Inhibit`'s
//! Logout flag) while it says why, as a file manager does while a copy runs, or only when a session
//! end asks through a monitor's query-end ([`on_query_end`]).

use crate::mutex::lock;
use crate::portal::{self, PORTAL, REQUEST};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;
use zbus::zvariant::OwnedVariant;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, Variant};

const INHIBIT: &str = "org.freedesktop.portal.Inhibit";
const FLAG_LOGOUT: u32 = 1;
/// A monitor's `session-state` while the session is about to end.
const SESSION_QUERY_END: u32 = 2;
/// How often a query-end hold asks its reason again while the session end waits on it.
const RECHECK: Duration = Duration::from_secs(1);
/// How long an Inhibit's Response is waited for.
const ANSWER: Duration = Duration::from_secs(25);

/// Hold off log off because of `reason` (one inhibitor per process, its reason the latest asked
/// for), or let it go with None. Sent from a thread of its own, so the caller never waits.
pub fn hold_logout(reason: Option<&str>) {
    static WORKER: Mutex<Option<Sender<Option<String>>>> = Mutex::new(None);
    let mut worker = lock(&WORKER);
    let mut want = reason.map(String::from);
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
    let _ = tx.send(want);
    *worker = Some(tx);
}

/// Holds what the latest message asks for: a reason that changes takes the new inhibitor before
/// the old one goes, so log off is never let through between them.
fn follow(rx: Receiver<Option<String>>, bus: impl Fn() -> zbus::Result<Connection>) {
    let mut held: Option<(String, OwnedObjectPath)> = None;
    while let Ok(mut want) = rx.recv() {
        want = rx.try_iter().last().unwrap_or(want);
        if held.as_ref().map(|(why, _)| why) == want.as_ref() {
            continue;
        }
        let old = held.take();
        if let Some(why) = want {
            match bus()
                .map_err(portal::Error::from)
                .and_then(|c| inhibit(&c, &why))
            {
                Ok(handle) => held = Some((why, handle)),
                Err(e) => log::info!("logout inhibitor {why:?}: {e}"),
            }
        }
        if let Some((_, handle)) = old
            && let Err(e) = bus().and_then(|conn| close(&conn, &handle))
        {
            log::info!("logout inhibitor {}: close: {e}", handle.as_str());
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
/// session starts to end, hold off log off for `reason()` if it gives one, then answer; let go
/// once `reason()` gives none ([`RECHECK`]) or the session runs on. `reason` runs on that thread,
/// so it reads what it needs itself.
pub fn on_query_end(reason: impl Fn() -> Option<String> + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("query-end".into())
        .spawn(move || {
            let followed = crate::session()
                .map_err(portal::Error::from)
                .and_then(|c| monitor(&c, reason));
            if let Err(e) = followed {
                log::info!("query-end monitor: {e}");
            }
        });
    if let Err(e) = spawned {
        log::warn!("query-end monitor: no thread: {e}");
    }
}

/// Follow the session's state through a monitor session until the bus closes ([`on_query_end`]).
fn monitor(conn: &Connection, reason: impl Fn() -> Option<String>) -> Result<(), portal::Error> {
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
    let mut hold = Hold { conn, handle: None };
    let mut ending = false;
    // Kept across signals, so a stream of them does not put the recheck off.
    let mut recheck = std::time::Instant::now();
    loop {
        let next = crate::wait(futures_lite::future::or(
            async { Some(states.next().await) },
            async {
                match hold.handle {
                    Some(_) => async_io::Timer::at(recheck).await,
                    None => std::future::pending().await,
                };
                None
            },
        ));
        let msg = match next {
            Some(Some(msg)) => msg?,
            Some(None) => return Ok(()),
            None => {
                recheck = std::time::Instant::now() + RECHECK;
                if reason().is_none() {
                    hold.release();
                }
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
        if now
            && !ending
            && let Some(why) = reason()
        {
            hold.take(&why);
            recheck = std::time::Instant::now() + RECHECK;
        }
        if !now {
            hold.release();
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
    handle: Option<OwnedObjectPath>,
}

impl Hold<'_> {
    fn take(&mut self, why: &str) {
        self.release();
        match inhibit(self.conn, why) {
            Ok(h) => self.handle = Some(h),
            Err(e) => log::info!("query-end monitor: hold {why:?}: {e}"),
        }
    }

    fn release(&mut self) {
        if let Some(h) = self.handle.take() {
            close(self.conn, &h).unwrap_or_else(|e| log::info!("query-end monitor: let go: {e}"));
        }
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portal::PORTAL_PATH;
    use crate::testbus::{Bus, bus, connect, until};
    use std::collections::HashMap;
    use std::sync::Arc;
    use zbus::zvariant::OwnedVariant;

    type Heard = Arc<Mutex<Vec<String>>>;
    /// The request handles the frontend gave out, in turn.
    type Handles = Arc<Mutex<Vec<String>>>;

    /// When the frontend's Response comes: ahead of its method reply, or once the test serves the
    /// Request the way a backend does after a slow Inhibit.
    #[derive(Clone, Copy, Debug)]
    enum Answer {
        BeforeReply,
        Later,
        /// As `BeforeReply`, and every `QueryEndResponse` fails.
        RefuseQueryEnd,
    }

    /// The frontend's Inhibit. Its Request objects stand in for the backend's: a Close that
    /// reaches one before it is served gets UnknownObject, as xdg-desktop-portal passes on.
    struct FakeInhibit(Heard, Answer, Handles);

    #[zbus::interface(name = "org.freedesktop.portal.Inhibit")]
    impl FakeInhibit {
        async fn inhibit(
            &self,
            window: String,
            flags: u32,
            options: HashMap<String, OwnedVariant>,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
            #[zbus(connection)] conn: &Connection,
        ) -> OwnedObjectPath {
            let reason = String::try_from(options["reason"].try_clone().unwrap()).unwrap();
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
            OwnedObjectPath::try_from(handle).unwrap()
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
            assert_eq!(
                session.as_str(),
                lock(&self.2)[0],
                "the monitor's own session"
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
        let (portal, client) = zbus::block_on(async {
            let c = connect(&bus.1).await;
            let fake = FakeInhibit(heard.clone(), answer, handles.clone());
            crate::testbus::serve(&c, PORTAL_PATH, fake).await;
            c.request_name(PORTAL).await.unwrap();
            (c, connect(&bus.1).await)
        });
        (bus, portal, client)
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
        tx.send(Some("Copying files".into())).unwrap();
        says(&heard, &["inhibit \"\" 1 Copying files"]);
        tx.send(Some("Copying files".into())).unwrap();
        tx.send(Some("Deleting files".into())).unwrap();
        says(
            &heard,
            &[
                "inhibit \"\" 1 Copying files",
                "inhibit \"\" 1 Deleting files",
                "close 0",
            ],
        );
        tx.send(None).unwrap();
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
            tx.send(Some("Copying files".into())).unwrap();
            until("the portal hears the ask", || !lock(&handles).is_empty());
            tx.send(None).unwrap();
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
    fn a_query_end_hold_comes_before_the_answer_and_goes_once_idle_or_running_again() {
        use std::sync::atomic::{AtomicBool, Ordering};
        if bus().is_none() {
            return;
        }
        let (heard, handles) = (Heard::default(), Handles::default());
        let (_bus, portal, client) = frontend(Answer::BeforeReply, &heard, &handles);
        let busy = Arc::new(AtomicBool::new(true));
        let reason = busy.clone();
        std::thread::spawn(move || {
            monitor(&client, || {
                reason.load(Ordering::SeqCst).then(|| "Running".into())
            })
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
        busy.store(false, Ordering::SeqCst);
        says(&heard, &[&held[..], &["close 0"]].concat());
        state(1);
        busy.store(true, Ordering::SeqCst);
        state(SESSION_QUERY_END);
        let again = ["inhibit \"\" 1 Running", "answered"];
        says(&heard, &[&held[..], &["close 0"], &again].concat());
        state(1);
        says(
            &heard,
            &[&held[..], &["close 0"], &again, &["close 1"]].concat(),
        );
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
            monitor(&client, || {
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
}
