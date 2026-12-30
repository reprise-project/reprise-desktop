//! What lets a program go on with a share allowed without Remember, over D-Bus.

use crate::inputlink::tests::{answer_syncs, fake_compositor, link_on, put_string, send};
use crate::wayland::{OutputInfo, ToplevelInfo};
use crate::*;
use reprisebus::testbus::until_async;
use std::os::unix::net::UnixStream;

const APP: &str = "org.example.A";
const SCREEN: &str = "DP-1";
const WINDOW: &str = "w1";
/// The compositor's version that tells of a Stop.
const STOPS: u32 = 17;

type Token = Option<(String, u32, OwnedVariant)>;

/// A desk with one screen and one window, whose person allows what is asked for.
struct FakeScreens {
    /// The screen's registry name.
    global: Mutex<u32>,
    share: Target,
    remember: bool,
    questions: Mutex<u32>,
    /// The last question's [`Offer::kept`].
    kept: Mutex<Option<Target>>,
    /// How many of the next questions the person cancels.
    cancels: Mutex<u32>,
    /// Runs once the next cast has started.
    on_cast: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Each cast's own end, by node.
    ends: Mutex<Vec<std::sync::mpsc::Sender<()>>>,
}

impl Screens for FakeScreens {
    fn list(&self, _: Option<&[String]>) -> Result<Listed, String> {
        let screen = OutputInfo {
            name: SCREEN.into(),
            global: *self.global.lock().unwrap(),
            ..Default::default()
        };
        let window = ToplevelInfo {
            identifier: WINDOW.into(),
            title: "Notes".into(),
            app_id: "notes".into(),
        };
        Ok((vec![screen], vec![window]))
    }

    fn windows(&self) -> Vec<reprisebus::tray::AppWindow> {
        Vec::new()
    }

    fn ask(
        &self,
        _: picker::Turn<'static>,
        _: &str,
        entries: Vec<picker::Entry>,
        offer: Offer,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> Option<(Target, bool)> {
        *self.questions.lock().unwrap() += 1;
        *self.kept.lock().unwrap() = offer.kept;
        assert!(entries.iter().any(|e| e.target == self.share));
        let mut cancels = self.cancels.lock().unwrap();
        if *cancels > 0 {
            *cancels -= 1;
            return None;
        }
        Some((self.share.clone(), self.remember))
    }

    fn cast(
        &self,
        target: Target,
        _: cast::CursorMode,
        _: cast::Capturer,
        _: String,
    ) -> Result<Cast, String> {
        let output = matches!(target, Target::Output(_)).then(|| *self.global.lock().unwrap());
        let mut ends = self.ends.lock().unwrap();
        let (cast, end) = Cast::idle(target, output, ends.len() as u32).ending();
        ends.push(end);
        if let Some(f) = self.on_cast.lock().unwrap().take() {
            f();
        }
        Ok(cast)
    }
}

struct Desk {
    client: zbus::Connection,
    portal: zbus::Connection,
    sessions: Sessions,
    lock: inhibit::Shared,
    screens: Arc<FakeScreens>,
    grants: grants::Grants,
    frontend: Frontend,
    compositor: UnixStream,
    /// The portal's `reprise_input_v1`.
    input: u32,
    _bus: lockmode::tests::Bus,
}

struct Asks<'a> {
    app: &'a str,
    sender: &'a str,
    cursor: u32,
    persist: u32,
    token: Token,
    /// The Start's own handle.
    request: Option<String>,
}

fn asks(token: &Token) -> Asks<'static> {
    let (cursor, token) = (CURSOR_EMBEDDED, token.clone());
    Asks { app: APP, sender: "1_42", cursor, persist: 2, token, request: None }
}

struct Went {
    path: ObjectPath<'static>,
    code: u32,
    persist: u32,
    token: Token,
}

impl Desk {
    async fn new(share: Target, remember: bool, version: u32) -> Desk {
        let bus = lockmode::tests::bus();
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let compositor = theirs.try_clone().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            tx.send(fake_compositor(&mut theirs, 2, version)).unwrap();
            answer_syncs(&mut theirs);
        });
        let link = link_on(ours);
        let input = rx.recv().unwrap();
        let screens = Arc::new(FakeScreens {
            global: Mutex::new(41),
            share,
            remember,
            questions: Mutex::default(),
            kept: Mutex::default(),
            cancels: Mutex::default(),
            on_cast: Mutex::default(),
            ends: Mutex::default(),
        });
        let (sessions, lock) = (Sessions::default(), inhibit::shared());
        lock.set_desktop_locked(false);
        let grants = grants::Grants::alone();
        let mut served = None;
        let (client, portal) = crate::tests::portal_with(&bus, |frontend| ScreenCast {
            sessions: sessions.clone(),
            frontend: served.insert(frontend).clone(),
            link: link.clone(),
            screens: screens.clone(),
            lock: lock.clone(),
            grants: grants.clone(),
        })
        .await;
        let frontend = served.unwrap();
        let stops = follow_stops(portal.clone(), sessions.clone(), lock.clone(), link);
        zruntime::spawn(stops).detach();
        Desk {
            client,
            portal,
            sessions,
            lock,
            screens,
            grants,
            frontend,
            compositor,
            input,
            _bus: bus,
        }
    }

    async fn screen() -> Desk {
        Desk::new(Target::Output(SCREEN.into()), false, STOPS).await
    }

    async fn call<B>(
        &self,
        method: &str,
        body: &B,
    ) -> zbus::Result<(u32, HashMap<String, OwnedVariant>)>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let reply =
            crate::tests::call_portal(&self.client, &self.portal, "ScreenCast", method, body);
        reply.await?.body().deserialize()
    }

    async fn share(&self, asks: Asks<'_>) -> Went {
        self.start(asks).await.unwrap()
    }

    async fn start(&self, asks: Asks<'_>) -> zbus::Result<Went> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = |at: String| ObjectPath::try_from(format!("{at}/t{n}")).unwrap();
        // The box of a sender that is not on the bus closes, so the request names none.
        let handle = path(format!("{REQUEST_PREFIX}app"));
        let session = path(format!("{SESSION_PREFIX}{}", asks.sender));
        let none: HashMap<&str, Variant<'_>> = HashMap::new();
        let body = (&handle, &session, asks.app, &none);
        assert_eq!(self.call("CreateSession", &body).await?.0, RESPONSE_OK);
        let mut sources: HashMap<&str, Variant<'_>> = HashMap::new();
        sources.insert("types", Variant::U32(SOURCE_MONITOR | SOURCE_WINDOW));
        sources.insert("cursor_mode", Variant::U32(asks.cursor));
        sources.insert("persist_mode", Variant::U32(asks.persist));
        if let Some(t) = asks.token {
            sources.insert("restore_data", Variant::from(t));
        }
        let body = (&handle, &session, asks.app, &sources);
        assert_eq!(self.call("SelectSources", &body).await?.0, RESPONSE_OK);
        let handle = asks.request.map_or(handle, |r| ObjectPath::try_from(r).unwrap());
        let start = (&handle, &session, asks.app, "", &none);
        let (code, mut results) = self.call("Start", &start).await?;
        Ok(Went {
            path: session,
            code,
            persist: u32::try_from(&results["persist_mode"]).unwrap(),
            token: results.remove("restore_data").map(|t| t.try_into().unwrap()),
        })
    }

    /// Starts under way, those with a box or those without.
    fn under_way(&self, boxed: bool) -> usize {
        lock(&self.frontend.requests).open.iter().filter(|o| o.boxed == boxed).count()
    }

    /// Starts that wait for a box.
    fn waiting(&self) -> usize {
        lock(&self.frontend.requests).open.iter().filter(|o| o.waits.is_some()).count()
    }

    /// The program closes the session, as the frontend passes it on.
    async fn close(&self, session: &Went) {
        let dest = self.portal.unique_name().unwrap().to_string();
        let iface = Some("org.freedesktop.impl.portal.Session");
        (self.client)
            .call_method(Some(dest.as_str()), &session.path, iface, "Close", &())
            .await
            .unwrap();
    }

    /// The person picks Stop sharing for `app` in the compositor's menu.
    fn stop(&self, app: &str) {
        tell_stop(&self.compositor, self.input, app);
    }

    fn questions(&self) -> u32 {
        *self.screens.questions.lock().unwrap()
    }

    fn live(&self) -> usize {
        self.sessions.lock().unwrap().len()
    }

    async fn all_closed(&self) {
        until_async("every session closes", || self.live() == 0).await;
    }
}

/// The compositor's word of a Stop for `app`.
pub(crate) fn tell_stop(compositor: &UnixStream, input: u32, app: &str) {
    let mut body = Vec::new();
    put_string(&mut body, app);
    send(&mut compositor.try_clone().unwrap(), input, 1, &body);
}

/// `$desk` is a [`Desk`] made by `$new` in the async `$body`.
macro_rules! on_desk {
    ($desk:ident = $new:expr, $body:block) => {
        zbus::block_on(async {
            let $desk = $new.await;
            $body
        })
    };
}

#[test]
fn a_program_goes_on_with_a_share_it_was_just_allowed_without_a_second_question() {
    for share in [Target::Output(SCREEN.into()), Target::Toplevel(WINDOW.into())] {
        on_desk!(desk = Desk::new(share.clone(), false, STOPS), {
            let first = desk.share(asks(&None)).await;
            assert_eq!((first.code, first.persist), (RESPONSE_OK, 1));
            let second = desk.share(asks(&first.token)).await;
            assert_eq!((second.code, second.persist), (RESPONSE_OK, 1));
            assert_eq!(desk.questions(), 1, "{share:?}");
            desk.close(&first).await;
            desk.close(&second).await;
            assert_eq!(desk.live(), 0);
            let third = desk.share(asks(&second.token)).await;
            assert_eq!((third.code, third.persist), (RESPONSE_OK, 1));
            assert_eq!(desk.questions(), 1, "{share:?}, just closed by the program");
        });
    }
}

#[test]
fn another_connection_app_or_cursor_mode_and_an_unknown_id_are_asked() {
    on_desk!(desk = Desk::screen(), {
        let first = desk.share(asks(&None)).await;
        let unknown = Some(restore_data(APP, "allowed:00112233445566778899aabbccddeeff"));
        let (_, _, of_b) = restore_data("org.example.B", &grant_of(&first.token));
        let of_b = Some((RESTORE_VENDOR.to_string(), RESTORE_VERSION, of_b));
        let cases = [
            ("another connection", Asks { sender: "1_43", ..asks(&first.token) }),
            ("another app with the token", Asks { app: "org.example.B", ..asks(&first.token) }),
            ("another app with the id", Asks { app: "org.example.B", ..asks(&of_b) }),
            ("another cursor mode", Asks { cursor: CURSOR_METADATA, ..asks(&first.token) }),
            ("a backend that restarted", asks(&unknown)),
        ];
        for (n, (name, by)) in (2..).zip(cases) {
            assert_eq!(desk.share(by).await.code, RESPONSE_OK);
            assert_eq!(desk.questions(), n, "{name}");
        }
        desk.share(asks(&first.token)).await;
        assert_eq!(desk.questions(), 6, "the share itself goes on");
    });
}

fn grant_of(token: &Token) -> String {
    grant_of_app(token, APP)
}

/// What a remembered token allows.
fn kept_of(token: &Token) -> String {
    kept_grant(token.as_ref().unwrap(), APP).unwrap().1.to_string()
}

fn grant_of_app(token: &Token, app: &str) -> String {
    restored_grant(token.as_ref().unwrap(), app).unwrap().to_string()
}

#[test]
fn a_stop_closes_every_session_of_the_share_and_the_next_is_asked() {
    on_desk!(desk = Desk::screen(), {
        let first = desk.share(asks(&None)).await;
        let second = desk.share(asks(&first.token)).await;
        desk.stop("org.example.B");
        desk.stop(APP);
        desk.all_closed().await;
        let again = desk.share(asks(&second.token)).await;
        assert_eq!((again.code, desk.questions()), (RESPONSE_OK, 2));
    });
}

#[test]
fn a_stop_after_the_program_closed_its_session_ends_the_share_too() {
    on_desk!(desk = Desk::screen(), {
        let first = desk.share(asks(&None)).await;
        // Its closing shows when the Stop was heard, as this share has no session left.
        let _other = desk.share(Asks { sender: "1_43", ..asks(&None) }).await;
        desk.close(&first).await;
        desk.stop(APP);
        desk.all_closed().await;
        desk.share(asks(&first.token)).await;
        assert_eq!(desk.questions(), 3);
    });
}

#[test]
fn a_stop_ends_its_share_while_another_apps_session_waits_to_close() {
    on_desk!(desk = Desk::screen(), {
        let other = Asks { app: "org.example.B", sender: "1_43", ..asks(&None) };
        let (first, second) = (desk.share(asks(&None)).await, desk.share(other).await);
        let (free, freed) = std::sync::mpsc::channel::<()>();
        let (took, taken) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            let _turn = lock(&CAST_TURN);
            took.send(()).unwrap();
            let _ = freed.recv();
        });
        taken.recv().unwrap();
        desk.stop(APP);
        desk.stop("org.example.B");
        let id = grant_of_app(&second.token, "org.example.B");
        let id = id.strip_prefix(ALLOWED).unwrap();
        let asker = shares::Asker::of("org.example.B", &second.path).unwrap();
        let goes_on = || (desk.lock.claim_share(id, &asker, CURSOR_EMBEDDED)).is_some();
        until_async("B's Stop goes on beside A's session", || !goes_on()).await;
        drop(free);
        holder.join().unwrap();
        desk.all_closed().await;
        drop(first);
    });
}

#[test]
fn a_cast_the_compositor_ended_ends_the_share_for_its_other_sessions() {
    on_desk!(desk = Desk::screen(), {
        let first = desk.share(asks(&None)).await;
        let second = desk.share(asks(&first.token)).await;
        assert_eq!((second.code, desk.live()), (RESPONSE_OK, 2));
        desk.screens.ends.lock().unwrap().remove(0);
        desk.all_closed().await;
        desk.share(asks(&second.token)).await;
        assert_eq!(desk.questions(), 2);
    });
}

#[test]
fn another_monitor_on_the_connector_is_asked_for() {
    on_desk!(desk = Desk::screen(), {
        let first = desk.share(asks(&None)).await;
        desk.close(&first).await;
        *desk.screens.global.lock().unwrap() = 77;
        desk.share(asks(&first.token)).await;
        assert_eq!(desk.questions(), 2);
    });
}

#[test]
fn a_lock_ends_the_share_and_leaves_its_live_session() {
    on_desk!(desk = Desk::screen(), {
        let first = desk.share(asks(&None)).await;
        desk.lock.set_desktop_locked(true);
        assert_eq!(desk.live(), 1);
        let locked = desk.share(asks(&first.token)).await;
        assert_eq!(desk.questions(), 2, "while locked");
        assert_eq!((locked.persist, locked.token), (0, None));
        desk.lock.set_desktop_locked(false);
        desk.share(asks(&first.token)).await;
        assert_eq!(desk.questions(), 3, "unlocked again");
    });
}

#[test]
fn a_restore_already_casting_when_its_share_ends_is_cancelled() {
    type End = fn(&inhibit::Shared);
    let ends: [(&str, End); 2] = [
        ("a lock", |lock| lock.set_desktop_locked(true)),
        ("a Stop", |lock| {
            assert_eq!(lock.shares.end_app(APP).len(), 1);
        }),
    ];
    for (name, end) in ends {
        on_desk!(desk = Desk::screen(), {
            let first = desk.share(asks(&None)).await;
            let lock = desk.lock.clone();
            *desk.screens.on_cast.lock().unwrap() = Some(Box::new(move || end(&lock)));
            let restored = desk.share(asks(&first.token)).await;
            assert_eq!(restored.code, RESPONSE_CANCELLED, "{name}");
            assert_eq!((restored.persist, restored.token), (0, None), "{name}");
            let sessions = desk.sessions.lock().unwrap();
            let casts = |p: &ObjectPath<'_>| {
                let s = sessions[p.as_str()].screencast().unwrap();
                s.casts.len()
            };
            assert_eq!((casts(&first.path), casts(&restored.path)), (1, 0), "{name}");
        });
    }
}

#[test]
fn nothing_goes_on_when_the_program_did_not_ask_or_the_compositor_tells_no_stop() {
    let screen = || Target::Output(SCREEN.into());
    on_desk!(desk = Desk::screen(), {
        let once = desk.share(Asks { persist: 0, ..asks(&None) }).await;
        assert_eq!((once.persist, once.token), (0, None));
    });
    on_desk!(desk = Desk::new(screen(), false, STOPS - 1), {
        let first = desk.share(asks(&None)).await;
        assert_eq!((first.code, first.persist), (RESPONSE_OK, 0));
        assert_eq!(first.token, None);
    });
}

#[test]
fn a_remembered_share_outlives_a_lock_and_its_connection() {
    on_desk!(desk = Desk::new(Target::Output(SCREEN.into()), true, STOPS), {
        let first = desk.share(asks(&None)).await;
        assert_eq!((first.code, first.persist), (RESPONSE_OK, 2));
        assert_eq!(kept_of(&first.token), "output:DP-1");
        desk.lock.set_desktop_locked(true);
        desk.lock.set_desktop_locked(false);
        let later = desk.share(Asks { sender: "1_43", ..asks(&first.token) }).await;
        assert_eq!((later.code, later.persist), (RESPONSE_OK, 2));
        assert_eq!(kept_of(&later.token), "output:DP-1");
        assert_eq!(desk.questions(), 1);
    });
}

#[test]
fn a_stop_makes_the_next_remembered_start_ask_and_an_allow_brings_the_permission_back() {
    on_desk!(desk = Desk::new(Target::Toplevel(WINDOW.into()), true, STOPS), {
        let first = desk.share(asks(&None)).await;
        assert_eq!(kept_of(&first.token), "toplevel:w1");
        assert_eq!(*desk.screens.kept.lock().unwrap(), None);
        desk.stop(APP);
        *desk.screens.cancels.lock().unwrap() = 1;
        let quick = desk.share(asks(&first.token)).await;
        assert_eq!((quick.code, quick.persist), (RESPONSE_CANCELLED, 0));
        assert_eq!(desk.questions(), 2);
        // The frontend dropped the token as the start before used it.
        let other_connection = Asks { sender: "1_43", ..asks(&None) };
        let again = desk.share(other_connection).await;
        assert_eq!((again.code, again.persist), (RESPONSE_OK, 2));
        assert_eq!(desk.questions(), 3, "a Cancel leaves it asking");
        assert_eq!(*desk.screens.kept.lock().unwrap(), Some(desk.screens.share.clone()));
        assert_eq!(kept_of(&again.token), "toplevel:w1");
        let later = desk.share(asks(&again.token)).await;
        assert_eq!((later.code, later.persist), (RESPONSE_OK, 2));
        assert_eq!(desk.questions(), 3, "remembered as before");
    });
}

#[test]
fn a_share_allowed_without_remember_leaves_the_apps_other_permissions_asking() {
    on_desk!(desk = Desk::screen(), {
        let id = grants::tests::ID;
        desk.grants.list(stops::Kind::Screen, APP, id).await;
        let remembered = Some(kept_data(APP, id, "output:DP-1"));
        desk.stop(APP);
        for n in 1..=2 {
            let went = desk.share(asks(&remembered)).await;
            assert_eq!((went.code, went.persist), (RESPONSE_OK, 1));
            assert_eq!(desk.questions(), n);
        }
        desk.share(asks(&None)).await;
        assert_eq!(desk.questions(), 3);
        let kept = desk.screens.kept.lock().unwrap().clone();
        assert_eq!(kept, None, "not to be remembered any more");
    });
}

#[test]
fn a_stop_of_another_app_leaves_a_remembered_start_without_a_question() {
    on_desk!(desk = Desk::new(Target::Output(SCREEN.into()), true, STOPS), {
        let first = desk.share(asks(&None)).await;
        desk.stop("org.example.B");
        assert_eq!(desk.share(asks(&first.token)).await.code, RESPONSE_OK);
        assert_eq!(desk.questions(), 1);
    });
}

#[test]
fn a_remembered_start_for_the_connection_alone_gets_a_token_of_its_own() {
    on_desk!(desk = Desk::new(Target::Output(SCREEN.into()), true, STOPS), {
        let id = |went: &Went| {
            let token = went.token.as_ref().unwrap();
            kept_grant(token, APP).unwrap().0.to_string()
        };
        let first = desk.share(asks(&None)).await;
        let same = desk.share(asks(&first.token)).await;
        assert_eq!(id(&same), id(&first));
        let once = Asks { persist: 1, ..asks(&first.token) };
        let once = desk.share(once).await;
        assert_eq!((once.code, once.persist), (RESPONSE_OK, 1));
        assert_ne!(id(&once), id(&first));
        assert_eq!(desk.questions(), 1);
        desk.share(asks(&first.token)).await;
        assert_eq!(desk.questions(), 2, "the first token restores no more");
    });
}

#[test]
fn a_remembered_start_whose_permission_is_forgotten_on_its_way_is_cancelled() {
    on_desk!(desk = Desk::new(Target::Output(SCREEN.into()), true, STOPS), {
        let first = desk.share(asks(&None)).await;
        let forget = |grants: grants::Grants| {
            zbus::block_on(grants.revoke(stops::Kind::Screen, APP));
        };
        let grants = desk.grants.clone();
        *desk.screens.on_cast.lock().unwrap() = Some(Box::new(move || forget(grants)));
        let second = desk.share(asks(&first.token)).await;
        assert_eq!((second.code, desk.questions()), (RESPONSE_CANCELLED, 1));
        let third = desk.share(asks(&first.token)).await;
        assert_eq!((third.code, desk.questions()), (RESPONSE_OK, 2));
        assert!(third.token.is_some(), "allowed anew");
        assert_eq!(desk.share(asks(&third.token)).await.code, RESPONSE_OK);
        assert_eq!(desk.questions(), 2);
        let grants = desk.grants.clone();
        *desk.screens.on_cast.lock().unwrap() = Some(Box::new(move || forget(grants)));
        let asked = desk.share(asks(&None)).await;
        assert_eq!(asked.code, RESPONSE_OK, "the person allowed this one");
        let kept = asked.token.as_ref().and_then(|t| kept_grant(t, APP));
        assert_eq!(kept, None, "but not the next");
    });
}

#[test]
fn a_remembered_start_already_casting_when_its_app_is_stopped_is_cancelled() {
    on_desk!(desk = Desk::new(Target::Output(SCREEN.into()), true, STOPS), {
        let first = desk.share(asks(&None)).await;
        let (compositor, input) = (desk.compositor.try_clone().unwrap(), desk.input);
        *desk.screens.on_cast.lock().unwrap() =
            Some(Box::new(move || tell_stop(&compositor, input, APP)));
        let second = desk.share(asks(&first.token)).await;
        assert_eq!(second.code, RESPONSE_CANCELLED);
        assert_eq!(desk.questions(), 1);
        // The frontend dropped the token as that start used it.
        let third = desk.share(asks(&None)).await;
        assert_eq!((third.code, desk.questions()), (RESPONSE_OK, 2));
        let kept = desk.screens.kept.lock().unwrap().clone();
        assert_eq!(kept, Some(Target::Output(SCREEN.into())));
    });
}

#[test]
fn after_five_cancelled_starts_within_a_minute_those_that_wait_and_the_next_fail_unasked() {
    zbus::block_on(async {
        let desk = Desk::screen().await;
        *desk.screens.cancels.lock().unwrap() = 7;
        for _ in 0..4 {
            assert_eq!(desk.share(asks(&None)).await.code, RESPONSE_CANCELLED);
        }
        let start = || desk.share(asks(&None));
        let three = futures_lite::future::zip(start(), futures_lite::future::zip(start(), start()));
        let turn = blocking::unblock(|| picker::turn(&AtomicBool::new(false))).await;
        let answer = async {
            until_async("two wait for the fifth answer", || desk.waiting() == 2).await;
            drop(turn);
        };
        let ((a, (b, c)), ()) = futures_lite::future::zip(three, answer).await;
        let mut codes = [a.code, b.code, c.code];
        codes.sort();
        assert_eq!(codes, [RESPONSE_CANCELLED, RESPONSE_OTHER, RESPONSE_OTHER]);
        let path = |prefix: &str| ObjectPath::try_from(format!("{prefix}1_43/next")).unwrap();
        let none: HashMap<&str, Variant<'_>> = HashMap::new();
        let body = (path(REQUEST_PREFIX), path(SESSION_PREFIX), APP, "", none);
        let next =
            crate::tests::call_portal(&desk.client, &desk.portal, "ScreenCast", "Start", &body);
        let failed = next.await.unwrap_err().to_string();
        assert!(failed.contains("LimitsExceeded"), "from another connection: {failed}");
        assert_eq!(desk.questions(), 5);
    });
}

#[test]
fn starts_that_show_no_box_go_live_beside_an_apps_two_boxes_and_further_boxes_wait_for_them() {
    on_desk!(desk = Desk::new(Target::Output(SCREEN.into()), true, STOPS), {
        let id = grants::tests::ID;
        desk.grants.list(stops::Kind::Screen, APP, id).await;
        let remembered = Some(kept_data(APP, id, "output:DP-1"));
        let unplugged = Some(kept_data(APP, id, "output:DP-9"));
        let turn = blocking::unblock(|| picker::turn(&AtomicBool::new(false))).await;
        let two =
            || futures_lite::future::zip(desk.share(asks(&None)), desk.share(asks(&unplugged)));
        let beside = async {
            until_async("two wait for the two boxes", || desk.waiting() == 2).await;
            assert_eq!(desk.under_way(true), 2);
            let (cast, go_on) = std::sync::mpsc::channel::<()>();
            *desk.screens.on_cast.lock().unwrap() = Some(Box::new(move || {
                let _ = go_on.recv();
            }));
            let start = || desk.share(asks(&remembered));
            let three =
                futures_lite::future::zip(start(), futures_lite::future::zip(start(), start()));
            let let_go = async {
                until_async("three starts at once", || desk.under_way(false) == 5).await;
                drop(cast);
            };
            let ((a, (b, c)), ()) = futures_lite::future::zip(three, let_go).await;
            assert_eq!([a.code, b.code, c.code], [RESPONSE_OK; 3]);
            assert_eq!((desk.questions(), desk.waiting()), (0, 2));
            drop(turn);
        };
        let four = futures_lite::future::zip(two(), two());
        let (((a, b), (c, d)), ()) = futures_lite::future::zip(four, beside).await;
        assert_eq!([a.code, b.code, c.code, d.code], [RESPONSE_OK; 4]);
        assert_eq!(desk.questions(), 4);
    });
}

#[test]
fn a_start_that_waits_ends_unasked_once_it_is_closed_or_its_program_leaves() {
    on_desk!(desk = Desk::screen(), {
        let changes = owner_changes(&desk.portal).await.unwrap();
        let (portal, sessions) = (desk.portal.clone(), desk.sessions.clone());
        let inhibits = inhibit::shared();
        let watch = watch_frontends(portal, changes, desk.frontend.clone(), sessions, inhibits);
        zruntime::spawn(watch).detach();
        let turn = blocking::unblock(|| picker::turn(&AtomicBool::new(false))).await;
        let two = futures_lite::future::zip(desk.share(asks(&None)), desk.share(asks(&None)));
        let beside = async {
            until_async("the app's two boxes", || desk.under_way(true) == 2).await;
            let mut app = Some(reprisebus::testbus::connect(&desk._bus.1).await);
            let sender = app.as_ref().unwrap().unique_name().unwrap()[1..].replace('.', "_");
            // Three closes of a box would hold the app off.
            for from in ["app", "app", "app", &sender] {
                let handle = format!("{REQUEST_PREFIX}{from}/t");
                let third = Asks { request: Some(handle.clone()), ..asks(&None) };
                let end = async {
                    until_async("the third waits", || desk.waiting() == 1).await;
                    if from == sender {
                        return app.take().unwrap().close().await.unwrap();
                    }
                    let close = crate::tests::close_request;
                    close(&desk.client, &desk.portal, &handle).await.unwrap();
                };
                let (third, ()) = futures_lite::future::zip(desk.share(third), end).await;
                assert_eq!((third.code, desk.questions()), (RESPONSE_OTHER, 0), "{from}");
                assert_eq!(desk.under_way(true), 2);
            }
            drop(turn);
        };
        let ((first, second), ()) = futures_lite::future::zip(two, beside).await;
        let next = desk.share(asks(&None)).await;
        assert_eq!([first.code, second.code, next.code], [RESPONSE_OK; 3]);
    });
}
