//! `org.freedesktop.impl.portal.RemoteDesktop` v2 over libei: input granted by the permit dialog,
//! or without it to the enabled server (`trusted`); keyboard and pointer Notify use reprise_keys_v1.

use crate::inputlink::{Link, LockScreenHandle, Owner, Pointer, live};
use crate::inputproto::reprise_input_v1::Device;
use crate::stops::Kind;
use crate::wayland::Target;
use crate::{
    CastState, RESPONSE_CANCELLED, RESPONSE_OK, RESPONSE_OTHER, SessionData, SessionKind, Sessions,
};
use reprisebus::permissions::GRANT_PROMPTS;
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use zbus::{ObjectPath, OwnedVariant, SerializeDict, Type, Variant};

pub const DEVICE_KEYBOARD: u32 = Device::Keyboard as u32;
pub const DEVICE_POINTER: u32 = Device::Pointer as u32;
/// The bit a remembered grant sets beside the devices when it shares the clipboard.
const GRANT_CLIPBOARD: u32 = 1 << 8;
const RESTORE_TAG: &str = "remote-desktop";

#[derive(Default)]
pub(crate) struct RemoteSession {
    devices: u32,
    persist: u32,
    /// The id in [`crate::grants::Grants`] of the remembered grant restored.
    restored: Option<String>,
    /// The remembered grant restored shares the clipboard.
    restored_clipboard: bool,
    /// The remembered grant restored lets the session answer permission prompts.
    restored_prompts: bool,
    /// The session may answer permission prompts: the person ticked it, now or as they remembered
    /// the grant, and took it back by no Forget since.
    pub(crate) prompts: bool,
    granted: bool,
    /// Started for the remote desktop server without a dialog (`crate::trusted`).
    trusted: bool,
    /// The app id the frontend created the session for.
    pub(crate) app_id: String,
    eis: Option<crate::inputlink::EisHandle>,
    keys: Option<crate::inputlink::KeysHandle>,
    pub(crate) screencast: CastState,
    /// Held while the session casts lock mode's screens (`crate::lockmode`).
    pub(crate) lock: Option<Arc<crate::inputlink::LockScreenHandle>>,
    /// The balloon a start from a remembered grant showed.
    pub(crate) notice: Option<crate::remotenotice::Shown>,
    pub(crate) clipboard: crate::clipboard::Access,
}

pub struct RemoteDesktop {
    pub sessions: Sessions,
    /// None when the compositor offered no `reprise_input_v1`; every method then fails rather than
    /// pretending to grant.
    pub link: Option<Link>,
    pub frontend: crate::Frontend,
    pub notices: crate::remotenotice::Notices,
    pub ask: Ask,
    pub(crate) screens: Arc<dyn crate::Screens>,
    pub(crate) grants: crate::grants::Grants,
}

/// The permit dialog, [`crate::permit::ask_remote`] outside tests.
pub type Ask = fn(
    crate::permit::Kind,
    &str,
    crate::permit::Offers,
    Option<String>,
    Arc<AtomicBool>,
) -> crate::permit::RemoteAnswer;

#[derive(SerializeDict, Type)]
#[zvariant(signature = "a{sv}")]
struct StartResults {
    devices: u32,
    clipboard_enabled: bool,
    persist_mode: u32,
    restore_data: Option<(String, u32, OwnedVariant)>,
    streams: Vec<(u32, crate::StreamProps)>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.RemoteDesktop")]
impl RemoteDesktop {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }

    #[zbus(property)]
    fn available_device_types(&self) -> u32 {
        DEVICE_KEYBOARD | DEVICE_POINTER
    }

    #[allow(clippy::too_many_arguments)]
    async fn create_session(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        app_id: String,
        _options: HashMap<String, Variant<'_>>,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedVariant>)> {
        self.frontend.check(&hdr).await?;
        crate::check_session(&session_handle)?;
        if live(&self.link).is_none() {
            return Ok((RESPONSE_OTHER, HashMap::new()));
        }
        self.grants.ready().await;
        log::info!(
            "RemoteDesktop.CreateSession {} for {app_id:?}",
            session_handle.as_str()
        );
        crate::replace_session(
            &self.sessions,
            session_handle.to_string(),
            SessionData::new(
                crate::sender(&hdr),
                SessionKind::RemoteDesktop(Box::new(RemoteSession {
                    devices: DEVICE_KEYBOARD | DEVICE_POINTER,
                    app_id: app_id.clone(),
                    ..Default::default()
                })),
            ),
        )
        .await;
        server
            .at(
                session_handle.clone(),
                crate::Session {
                    path: session_handle.clone().into(),
                    sessions: self.sessions.clone(),
                },
            )
            .await?;
        let (owner, key) = (crate::sender(&hdr), session_handle.as_str());
        if crate::frontend_left(conn, &self.frontend, &self.sessions, &owner, key).await {
            return Ok((RESPONSE_OTHER, HashMap::new()));
        }
        Ok((RESPONSE_OK, HashMap::new()))
    }

    async fn select_devices(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        app_id: String,
        options: HashMap<String, Variant<'_>>,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedVariant>)> {
        self.frontend.check(&hdr).await?;
        if live(&self.link).is_none() {
            return Ok((RESPONSE_OTHER, HashMap::new()));
        }
        let restored = match options
            .get("restore_data")
            .and_then(|v| our_grant(v, &app_id))
        {
            Some(g) if self.grants.claim(Kind::Control, &app_id, &g.id).await => Some(g),
            _ => None,
        };
        let mut sessions = self.sessions.lock().unwrap();
        let Some(s) = sessions
            .get_mut(session_handle.as_str())
            .and_then(SessionData::remote_mut)
        else {
            return Ok((RESPONSE_OTHER, HashMap::new()));
        };
        if let Some(t) = options.get("types").and_then(|v| u32::try_from(v).ok()) {
            s.devices = t & (DEVICE_KEYBOARD | DEVICE_POINTER);
        }
        if let Some(p) = options
            .get("persist_mode")
            .and_then(|v| u32::try_from(v).ok())
        {
            s.persist = p;
        }
        s.restored = restored.as_ref().map(|g| g.id.clone());
        let mask = restored.as_ref().map_or(0, |g| g.mask);
        s.restored_clipboard = mask & GRANT_CLIPBOARD != 0;
        s.restored_prompts = mask & GRANT_PROMPTS != 0;
        if restored.is_some() {
            s.devices &= mask;
        }
        // The frontend passes a token only here, so the picture it remembers is restored here too.
        s.screencast.restore =
            restored.and_then(|g| Some(crate::Restore::Remembered(g.target?, g.id)));
        log::info!(
            "RemoteDesktop.SelectDevices devices={} persist={} restored={}",
            s.devices,
            s.persist,
            s.restored.is_some()
        );
        Ok((RESPONSE_OK, HashMap::new()))
    }

    #[allow(clippy::too_many_arguments)]
    async fn start(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        app_id: String,
        parent_window: String,
        options: HashMap<String, Variant<'_>>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<(u32, StartResults)> {
        let asker = self.frontend.check(&hdr).await?;
        let request = crate::Served::new(server, &handle, &asker, &app_id).await?;
        let out = self
            .begin(
                &request,
                conn,
                &session_handle,
                app_id,
                parent_window,
                &options,
            )
            .await;
        request.end().await;
        Ok(out)
    }

    #[zbus(name = "ConnectToEIS")]
    async fn connect_to_eis(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        app_id: String,
        _options: HashMap<String, Variant<'_>>,
    ) -> zbus::fdo::Result<zbus::OwnedFd> {
        self.frontend.check(&hdr).await?;
        let theirs = self.connect_sender(session_handle.as_str())?;
        log::info!("RemoteDesktop.ConnectToEIS for {app_id:?}");
        Ok(theirs.into())
    }

    async fn notify_pointer_motion(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        _o: HashMap<String, Variant<'_>>,
        dx: f64,
        dy: f64,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        finite(&[dx, dy])?;
        self.with_pointer(&session_handle, |_| Ok(Pointer::Motion(dx, dy)))
    }
    async fn notify_pointer_motion_absolute(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        _o: HashMap<String, Variant<'_>>,
        stream: u32,
        x: f64,
        y: f64,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        finite(&[x, y])?;
        self.with_pointer(&session_handle, |s| {
            match s.screencast.casts.iter().find(|c| c.node_id == stream) {
                Some(c) => match &c.target {
                    Target::Output(name) => Ok(Pointer::MotionAbsolute(name.clone(), x, y)),
                    Target::Toplevel(_) => Err(invalid("a window stream takes no absolute motion")),
                },
                None => Err(invalid("no such stream in the session")),
            }
        })
    }
    async fn notify_pointer_button(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        _o: HashMap<String, Variant<'_>>,
        button: i32,
        state: u32,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        let button = u32::try_from(button).map_err(|_| invalid("a negative button"))?;
        self.with_pointer(&session_handle, |_| Ok(Pointer::Button(button, state != 0)))
    }
    async fn notify_pointer_axis(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        _o: HashMap<String, Variant<'_>>,
        dx: f64,
        dy: f64,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        finite(&[dx, dy])?;
        self.with_pointer(&session_handle, |_| Ok(Pointer::Axis(dx, dy)))
    }
    async fn notify_pointer_axis_discrete(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        _o: HashMap<String, Variant<'_>>,
        axis: u32,
        steps: i32,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        let vertical = match axis {
            0 => true,
            1 => false,
            _ => return Err(invalid("axis is 0 or 1")),
        };
        self.with_pointer(&session_handle, |_| Ok(Pointer::Wheel { vertical, steps }))
    }
    async fn notify_keyboard_keycode(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        _o: HashMap<String, Variant<'_>>,
        keycode: i32,
        state: u32,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        self.with_keys(&session_handle, DEVICE_KEYBOARD, |k| {
            k.key(keycode as u32, state != 0)
        })
    }
    async fn notify_keyboard_keysym(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        session_handle: ObjectPath<'_>,
        _o: HashMap<String, Variant<'_>>,
        keysym: i32,
        state: u32,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        self.with_keys(&session_handle, DEVICE_KEYBOARD, |k| {
            k.keysym(keysym as u32, state != 0)
        })
    }
    async fn notify_touch_down(
        &self,
        _s: ObjectPath<'_>,
        _o: HashMap<String, Variant<'_>>,
        _stream: u32,
        _slot: u32,
        _x: f64,
        _y: f64,
    ) -> zbus::fdo::Result<()> {
        Err(unsupported())
    }
    async fn notify_touch_motion(
        &self,
        _s: ObjectPath<'_>,
        _o: HashMap<String, Variant<'_>>,
        _stream: u32,
        _slot: u32,
        _x: f64,
        _y: f64,
    ) -> zbus::fdo::Result<()> {
        Err(unsupported())
    }
    async fn notify_touch_up(
        &self,
        _s: ObjectPath<'_>,
        _o: HashMap<String, Variant<'_>>,
        _slot: u32,
    ) -> zbus::fdo::Result<()> {
        Err(unsupported())
    }
}

impl RemoteDesktop {
    /// Start once its request is served: the permit box, then the share picker for a session
    /// that also selected sources. A Close keeps a box not yet up away and closes one that is, and
    /// a request closed before the grant is granted nothing.
    async fn begin(
        &self,
        request: &crate::Served<'_>,
        conn: &zbus::Connection,
        session_handle: &ObjectPath<'_>,
        app_id: String,
        parent_window: String,
        options: &HashMap<String, Variant<'_>>,
    ) -> (u32, StartResults) {
        if live(&self.link).is_none() {
            return (RESPONSE_OTHER, empty());
        }
        let key = session_handle.to_string();
        let caller = crate::trusted::session_caller(conn, session_handle.as_str()).await;
        let trust = match caller {
            Some(_) => {
                use crate::trusted::{HANDOVER_UNIT, UNIT, unit_facts};
                crate::trusted::start_trusted(
                    &app_id,
                    caller,
                    unit_facts(conn, UNIT).await.as_ref(),
                    unit_facts(conn, HANDOVER_UNIT).await.as_ref(),
                )
            }
            None => None,
        };
        let trusted = trust.is_some();
        let (
            devices,
            mut grant_id,
            mut requested,
            asks_clipboard,
            restored_clipboard,
            restored_prompts,
            target,
        ) = {
            let mut sessions = self.sessions.lock().unwrap();
            let Some(s) = sessions.get_mut(&key).and_then(SessionData::remote_mut) else {
                return (RESPONSE_OTHER, empty());
            };
            if trusted {
                s.devices = DEVICE_KEYBOARD | DEVICE_POINTER;
            }
            s.trusted = trusted;
            let asks = matches!(s.clipboard, crate::clipboard::Access::Asked);
            let target = match &s.screencast.restore {
                Some(crate::Restore::Remembered(t, _)) => Some(t.clone()),
                _ => None,
            };
            (
                s.devices,
                s.restored.clone(),
                s.persist,
                asks,
                s.restored_clipboard,
                s.restored_prompts,
                target,
            )
        };
        // The server's own session syncs the clipboard itself.
        let offer_clipboard =
            asks_clipboard && !trusted && live(&self.link).is_some_and(Link::has_clipboard);
        // An app without an id can't be told from the one a prompt asks for.
        let offer_prompts =
            !app_id.is_empty() && !trusted && live(&self.link).is_some_and(Link::has_prompts);
        if let Some(p) = options
            .get("persist_mode")
            .and_then(|v| u32::try_from(v).ok())
        {
            requested = p;
        }
        if trusted {
            log::info!("RemoteDesktop.Start for {app_id:?}: trusted");
            requested = 0;
        }
        // The parent of the permit box or the share picker, resolved before the first of them
        // shows. A trusted session shows neither.
        let resolve = || {
            crate::dialog::Parent::resolve(
                &self.frontend,
                &self.link,
                request.handle(),
                &parent_window,
            )
        };
        let mut owner = None;
        // The person's Stop leaves the permission remembered, and this start asks for it again.
        let link = live(&self.link);
        let mut stops = link.map_or(0, |l| l.stops().count(&app_id));
        let restored = grant_id.is_some();
        let asked_again = match link {
            Some(l) if restored && !trusted => l.asks_again(Kind::Control, &app_id).await,
            _ => false,
        };
        let restored = restored && !asked_again;
        let shared = if restored_clipboard {
            GRANT_CLIPBOARD
        } else {
            0
        };
        let whole = grant(devices | shared, target.as_ref());
        // The frontend dropped the token as this start used it, so a Stop on the way leaves the
        // permission here, without the leave to answer prompts: the next start asks for it anew.
        let hold_stopped = |link: Option<&Link>| {
            if let Some(l) = link.filter(|_| restored && !trusted) {
                (l.stops()).hold(Kind::Control, &app_id, Some(whole.clone()));
            }
        };
        // An earlier start asked and was refused: the frontend has the grant no more.
        let mut held = false;
        if let Some(l) = link.filter(|_| !restored && !trusted) {
            if asked_again {
                (l.stops()).hold(Kind::Control, &app_id, Some(whole.clone()));
            } else {
                held = l.stops().held(Kind::Control, &app_id).is_some();
            }
        }
        let mut clipboard = offer_clipboard && restored && restored_clipboard;
        let mut prompts = offer_prompts && restored && restored_prompts;
        let mut remember = restored;
        if !restored && !trusted {
            let id = app_id.clone();
            let parent = owner.insert(resolve().await).handle.clone();
            let ask = self.ask;
            let offers = crate::permit::Offers {
                remember: (requested > 0).then_some(asked_again || held),
                clipboard: offer_clipboard.then_some(asked_again && restored_clipboard),
                prompts: offer_prompts,
            };
            let session = Some((&self.sessions, key.as_str()));
            let answer = request.ask(session, move |c| {
                ask(
                    crate::permit::Kind::RemoteControl(crate::permit::Devices::from_mask(devices)),
                    &id,
                    offers,
                    parent,
                    c,
                )
            });
            let Some(answer) = answer.await else {
                return closed(&app_id);
            };
            if !self.sessions.lock().unwrap().contains_key(&key) {
                return (RESPONSE_CANCELLED, empty());
            }
            clipboard = offer_clipboard && answer.clipboard;
            prompts = offer_prompts && answer.prompts;
            stops = live(&self.link).map_or(0, |l| l.stops().count(&app_id));
            match answer.answer {
                crate::permit::Answer::Allow { remember: r } => {
                    if request.closed() {
                        return closed(&app_id);
                    }
                    let prior = grant_id.take();
                    if r && requested > 0 {
                        grant_id = self.grants.give(Kind::Control, &app_id, prior).await;
                    } else if let Some(id) = prior {
                        self.grants.drop_one(Kind::Control, &app_id, &id).await;
                    }
                    remember = grant_id.is_some();
                }
                crate::permit::Answer::Deny | crate::permit::Answer::Dismissed => {
                    log::info!("RemoteDesktop.Start for {app_id:?} denied");
                    return (RESPONSE_CANCELLED, empty());
                }
            }
        }
        let mut persist = crate::granted_persist(requested, remember);
        // The frontend refuses a persist mode on ScreenCast.SelectSources in a remote desktop
        // session: the share picker offers Remember when this grant is remembered.
        if let Some(s) =
            (self.sessions.lock().unwrap().get_mut(&key)).and_then(SessionData::remote_mut)
        {
            s.screencast.persist_mode = persist;
        }
        // A session that also went through ScreenCast.SelectSources gets its picture here: the
        // frontend expects `streams` from this Start.
        let types = (self.sessions.lock().unwrap().get_mut(&key))
            .and_then(SessionData::remote_mut)
            .map(|s| s.screencast.types);
        let mut streams = Vec::new();
        let mut kept = None;
        let mut locked = None;
        match types {
            None => return (RESPONSE_CANCELLED, empty()),
            Some(0) => {}
            Some(_) => {
                if let Some(trust) = trust {
                    if request.closed() {
                        return closed(&app_id);
                    }
                    match crate::lockmode::begin(conn, caller, trust, live(&self.link)).await {
                        Ok(l) => locked = l,
                        Err(crate::lockmode::NotBegun) => return (RESPONSE_OTHER, empty()),
                    }
                }
                let pick = if trusted {
                    crate::lockmode::pick(locked.as_ref())
                } else {
                    crate::Pick::Ask
                };
                let parent = async {
                    if owner.is_none() {
                        owner = Some(resolve().await);
                    }
                    owner.as_ref().and_then(|o| o.handle.clone())
                };
                match crate::pick_and_cast(
                    &self.sessions,
                    request,
                    conn,
                    &key,
                    &app_id,
                    parent,
                    pick,
                    live(&self.link),
                    &self.screens,
                    None,
                    Kind::Control,
                    &self.grants,
                )
                .await
                {
                    Ok(st) => {
                        streams = st.streams;
                        kept = st.remembered;
                    }
                    Err(code) => {
                        hold_stopped(live(&self.link));
                        return (code, empty());
                    }
                }
            }
        }
        if let Some(l) = live(&self.link).filter(|_| !trusted) {
            l.stops_heard().await;
        }
        // A Forget on the way leaves an unasked start nothing to go on, and one the person allowed
        // nothing to keep.
        let mut forgotten = false;
        if let Some(id) = grant_id.take() {
            grant_id = (self.grants.keep(Kind::Control, &app_id, &id, persist)).await;
            forgotten = grant_id.is_none();
        }
        if forgotten {
            persist = 0;
            prompts = false;
        }
        let stopped = match live(&self.link) {
            Some(l) if !trusted => {
                let allowed = remember && !restored;
                !request.closed() && !l.stops().begin(Kind::Control, &app_id, stops, allowed)
            }
            _ => false,
        };
        if (asked_again || held)
            && !remember
            && let Some(l) = live(&self.link)
        {
            l.stops().hold(Kind::Control, &app_id, None);
        }
        if stopped || forgotten && restored || request.closed() {
            if !forgotten {
                hold_stopped(live(&self.link));
            }
            let casts = (self.sessions.lock().unwrap().get_mut(&key))
                .and_then(SessionData::remote_mut)
                .map(|s| std::mem::take(&mut s.screencast.casts));
            crate::stop_casts(casts.unwrap_or_default()).await;
            return closed(&app_id);
        }
        log::info!(
            "RemoteDesktop.Start for {app_id:?}: devices {devices}, persist {persist}, streams {}",
            streams.len()
        );
        let follow = locked.map(|l| l.hold(conn.clone(), self.sessions.clone(), key.clone()));
        let refused = {
            let mut sessions = self.sessions.lock().unwrap();
            let Some(data) = sessions.get_mut(&key) else {
                return (RESPONSE_CANCELLED, empty());
            };
            let owner = data.owner.clone();
            let Some(s) = data.remote_mut() else {
                return (RESPONSE_CANCELLED, empty());
            };
            // Read under the sessions' lock, so a Stop either came first and leaves the session
            // unstarted, or finds it started (`follow_stops`).
            let count = live(&self.link).map_or(stops, |l| l.stops().count(&app_id));
            if !trusted && count != stops {
                Some(std::mem::take(&mut s.screencast.casts))
            } else {
                let (lock, follow) = follow.unzip();
                s.prompts = prompts;
                s.grant(live(&self.link), lock);
                if let Some(follow) = follow {
                    zruntime::spawn(follow).detach();
                }
                let granted = (live(&self.link).filter(|_| clipboard)).and_then(|link| {
                    crate::clipboard::grant(conn, &self.sessions, &key, owner, link)
                });
                clipboard = granted.is_some();
                s.clipboard = granted.unwrap_or_default();
                None
            }
        };
        if let Some(casts) = refused {
            if !forgotten {
                hold_stopped(live(&self.link));
            }
            crate::stop_casts(casts).await;
            return closed(&app_id);
        }
        // A Forget since found no session that controls, or may answer prompts, yet.
        if let Some(id) = &grant_id
            && !self.grants.stands(Kind::Control, &app_id, id).await
        {
            if restored {
                let data = self.sessions.lock().unwrap().remove(&key);
                crate::end_session(conn, &key, data).await;
                return closed(&app_id);
            }
            if let Some(s) =
                (self.sessions.lock().unwrap().get_mut(&key)).and_then(SessionData::remote_mut)
            {
                s.forbid_prompts();
            }
            persist = 0;
        }
        if restored && !trusted {
            let sessions = self.sessions.clone();
            let show = (self.notices.clone()).show(conn.clone(), sessions, key, app_id.clone());
            zruntime::spawn(show).detach();
        }
        let kept_clipboard = if restored || asked_again && !offer_clipboard {
            restored_clipboard
        } else {
            clipboard
        };
        // An older compositor lets no session answer, which leaves a remembered choice as it was.
        let kept_prompts = prompts || restored && restored_prompts;
        let granted = devices
            | if kept_clipboard { GRANT_CLIPBOARD } else { 0 }
            | if kept_prompts { GRANT_PROMPTS } else { 0 };
        let restore_data = (grant_id.filter(|_| persist > 0))
            .map(|id| crate::kept_data(&app_id, &id, &grant(granted, kept.as_ref())));
        log::info!("RemoteDesktop.Start for {app_id:?}: clipboard {clipboard}, prompts {prompts}");
        (
            RESPONSE_OK,
            StartResults {
                devices,
                clipboard_enabled: clipboard,
                persist_mode: persist,
                restore_data,
                streams,
            },
        )
    }
}

/// Start's answer to a closed request, which grants nothing.
fn closed(app_id: &str) -> (u32, StartResults) {
    log::info!("RemoteDesktop.Start for {app_id:?}: closed");
    (RESPONSE_CANCELLED, empty())
}

impl RemoteSession {
    /// Granted, holding `lock` while it casts lock mode, with a keys object from `link` if the
    /// keyboard or the pointer was granted and lock mode has not already ended.
    pub(crate) fn grant(&mut self, link: Option<&Link>, lock: Option<Arc<LockScreenHandle>>) {
        self.granted = true;
        self.lock = lock;
        if self.devices != 0 && !self.lock_ended() {
            self.keys = link.and_then(|l| l.create_keys(self.owner()));
            if let Some(k) = self.keys.as_ref().filter(|_| self.prompts) {
                k.answer_prompts(true);
            }
        }
    }

    /// The person took back the leave to answer permission prompts; the session goes on.
    pub(crate) fn forbid_prompts(&mut self) {
        self.prompts = false;
        if let Some(e) = &self.eis {
            e.answer_prompts(false);
        }
        if let Some(k) = &self.keys {
            k.answer_prompts(false);
        }
    }

    /// Whether Start granted the session.
    pub(crate) fn started(&self) -> bool {
        self.granted
    }

    /// Whether a Stop of `app` ends the session: the person let it control this computer for `app`.
    pub(crate) fn controls_for(&self, app: &str) -> bool {
        self.granted && !self.trusted && self.app_id == app
    }

    /// Whose session this is, so the compositor names the app while it holds input.
    fn owner(&self) -> Owner {
        match self.trusted {
            true => Owner::Server,
            false => Owner::App(self.app_id.clone()),
        }
    }

    /// A session whose lock mode ended takes no new input objects.
    fn lock_ended(&self) -> bool {
        self.lock.as_ref().is_some_and(|l| l.ended())
    }
}

impl RemoteDesktop {
    /// ConnectToEIS for `session`: our end goes to the compositor, theirs is returned.
    pub(crate) fn connect_sender(&self, session: &str) -> zbus::fdo::Result<OwnedFd> {
        let Some(link) = live(&self.link) else {
            return Err(zbus::fdo::Error::Failed("no input link".into()));
        };
        let mut sessions = self.sessions.lock().unwrap();
        let Some(s) = (sessions.get_mut(session))
            .and_then(SessionData::remote_mut)
            .filter(|s| s.granted)
        else {
            return Err(zbus::fdo::Error::Failed("no such session".into()));
        };
        if s.lock_ended() {
            return Err(zbus::fdo::Error::Failed("lock mode ended".into()));
        }
        let (ours, theirs) = crate::inputlink::socketpair()?;
        let sender = link.connect_sender(ours, s.devices, s.owner());
        if s.prompts {
            sender.answer_prompts(true);
        }
        s.eis = Some(sender);
        Ok(theirs)
    }

    /// Run `f` on the keys object of `session_handle`, a session granted `device`.
    fn with_keys(
        &self,
        session_handle: &ObjectPath<'_>,
        device: u32,
        f: impl FnOnce(&crate::inputlink::KeysHandle),
    ) -> zbus::fdo::Result<()> {
        self.with_session(session_handle, device, |s| {
            f(s.keys.as_ref().expect("with_session checked the keys"));
            Ok(())
        })
    }

    /// Send the pointer request `input` makes of `session_handle`, a session granted the pointer.
    fn with_pointer(
        &self,
        session_handle: &ObjectPath<'_>,
        input: impl FnOnce(&RemoteSession) -> zbus::fdo::Result<Pointer>,
    ) -> zbus::fdo::Result<()> {
        if !live(&self.link).is_some_and(Link::has_pointer) {
            return Err(zbus::fdo::Error::NotSupported(
                "the compositor takes no pointer without libei; use ConnectToEIS".into(),
            ));
        }
        self.with_session(session_handle, DEVICE_POINTER, |s| {
            let input = input(s)?;
            s.keys
                .as_ref()
                .expect("with_session checked the keys")
                .pointer(input);
            Ok(())
        })
    }

    fn with_session(
        &self,
        session_handle: &ObjectPath<'_>,
        device: u32,
        f: impl FnOnce(&RemoteSession) -> zbus::fdo::Result<()>,
    ) -> zbus::fdo::Result<()> {
        if live(&self.link).is_none() {
            return Err(zbus::fdo::Error::Failed("no input link".into()));
        }
        let mut sessions = self.sessions.lock().unwrap();
        let session = sessions
            .get_mut(session_handle.as_str())
            .and_then(SessionData::remote_mut)
            .filter(|s| s.devices & device != 0 && s.keys.is_some());
        let name = if device == DEVICE_POINTER {
            "pointer"
        } else {
            "keyboard"
        };
        match session {
            Some(s) => f(s),
            None => Err(zbus::fdo::Error::Failed(format!(
                "no session granted the {name}"
            ))),
        }
    }
}

fn unsupported() -> zbus::fdo::Error {
    zbus::fdo::Error::NotSupported("use ConnectToEIS".into())
}

fn invalid(why: &str) -> zbus::fdo::Error {
    zbus::fdo::Error::InvalidArgs(why.into())
}

fn finite(values: &[f64]) -> zbus::fdo::Result<()> {
    match values.iter().all(|v| v.is_finite()) {
        true => Ok(()),
        false => Err(invalid("a coordinate is not finite")),
    }
}

fn empty() -> StartResults {
    StartResults {
        devices: 0,
        clipboard_enabled: false,
        persist_mode: 0,
        restore_data: None,
        streams: Vec::new(),
    }
}

/// The grant a RemoteDesktop token carries: the devices with [`GRANT_CLIPBOARD`] and
/// [`GRANT_PROMPTS`], and the picture when the user also ticked Remember in the share picker.
fn grant(devices: u32, target: Option<&Target>) -> String {
    match target {
        Some(t) => format!("{RESTORE_TAG}:{devices};{}", crate::lastpick::encode(t)),
        None => format!("{RESTORE_TAG}:{devices}"),
    }
}

/// The devices with [`GRANT_CLIPBOARD`] and [`GRANT_PROMPTS`], and the picture of a RemoteDesktop
/// grant; None for any other.
pub(crate) fn parse_grant(grant: &str) -> Option<(u32, Option<Target>)> {
    let rest = grant.strip_prefix(RESTORE_TAG)?.strip_prefix(':')?;
    let (mask, target) = match rest.split_once(';') {
        Some((mask, t)) => (mask, Some(crate::lastpick::decode(t)?)),
        None => (rest, None),
    };
    let known = DEVICE_KEYBOARD | DEVICE_POINTER | GRANT_CLIPBOARD | GRANT_PROMPTS;
    let mask = mask.parse::<u32>().ok()? & known;
    Some((mask, target))
}

/// A remembered remote control grant as its token carries it.
#[derive(Debug, PartialEq)]
struct OurGrant {
    id: String,
    mask: u32,
    target: Option<Target>,
}

fn our_grant(v: &Variant<'_>, app_id: &str) -> Option<OurGrant> {
    let data = <(String, u32, OwnedVariant)>::try_from(v.try_to_owned().ok()?).ok()?;
    let (id, grant) = crate::kept_grant(&data, app_id)?;
    let (mask, target) = parse_grant(grant)?;
    let id = id.to_string();
    Some(OurGrant { id, mask, target })
}

pub(crate) fn display_name(app_id: &str) -> String {
    if app_id.is_empty() {
        return String::new();
    }
    app_entry(app_id).map_or_else(|| app_id.to_string(), |a| a.name)
}

/// The desktop entry of `app_id`, best first ([`reprisefs::apps::AppId::desktop_ids`]).
pub(crate) fn app_entry(app_id: &str) -> Option<reprisefs::apps::AppEntry> {
    let mut apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
    let at = (reprisefs::apps::AppId::new(app_id)?.desktop_ids().iter())
        .find_map(|id| apps.iter().position(|a| a.id == *id))?;
    Some(apps.swap_remove(at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RESTORE_VENDOR;
    use crate::grants::Forget;
    use crate::grants::tests::{FakeStore, ID, Rows, row};
    use crate::inputlink::tests::{
        fake_compositor, fake_compositor_with, link_on, put_string, request, send,
    };
    use crate::kept_data;
    use std::os::unix::net::UnixStream;
    use std::sync::Mutex;
    use std::time::Duration;

    const APP: &str = "org.example.Remote";

    /// A v9 compositor that ends each lock-mode object `console_unlocked` on its layout.
    fn unlocking_compositor(mut theirs: UnixStream) {
        const LOCK_SCREEN: u32 = 8;
        const SET_LAYOUT: u32 = 0;
        const ENDED: u32 = 2;
        const CONSOLE_UNLOCKED: u32 = 1;
        std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 9);
            let timeout = Some(Duration::from_secs(5));
            theirs.set_read_timeout(timeout).unwrap();
            let mut lock = None;
            while let Ok((object, opcode, body)) = request(&mut theirs) {
                match (object, opcode) {
                    (o, LOCK_SCREEN) if o == input => {
                        lock = Some(u32::from_ne_bytes(body[..4].try_into().unwrap()));
                    }
                    (o, SET_LAYOUT) if Some(o) == lock => {
                        send(&mut theirs, o, ENDED, &CONSOLE_UNLOCKED.to_ne_bytes());
                    }
                    _ => {}
                }
            }
        });
    }

    #[test]
    fn a_session_whose_lock_mode_ended_gets_no_keys_and_no_eis() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        unlocking_compositor(theirs);
        let link = link_on(ours);
        let lock = Arc::new(link.lock_screen(&[(0, 0, 1280, 720, 100)]).unwrap());
        let ended = zbus::block_on(lock.events().recv());
        assert!(matches!(ended, Ok(crate::inputlink::LockEvent::Ended(_))));
        assert!(lock.ended());
        let sessions = Sessions::default();
        let both = DEVICE_KEYBOARD | DEVICE_POINTER;
        for (key, lock) in [("/ended", Some(lock)), ("/shown", None)] {
            let mut session = RemoteSession {
                devices: both,
                ..RemoteSession::default()
            };
            session.grant(Some(&link), lock);
            let data =
                SessionData::new(":1.7".into(), SessionKind::RemoteDesktop(Box::new(session)));
            sessions.lock().unwrap().insert(key.into(), data);
        }
        let portal = RemoteDesktop {
            sessions: sessions.clone(),
            link: Some(link),
            frontend: crate::Frontend::default(),
            notices: Default::default(),
            ask: never_asked,
            screens: Arc::new(crate::LiveScreens),
            grants: crate::grants::Grants::alone(),
        };
        let keys = |key: &str| {
            let mut map = sessions.lock().unwrap();
            let s = map.get_mut(key).and_then(SessionData::remote_mut).unwrap();
            s.keys.is_some()
        };
        assert!(!keys("/ended"), "no keys object once lock mode ended");
        assert!(portal.connect_sender("/ended").is_err());
        assert!(keys("/shown"), "a session without lock mode gets its keys");
        assert!(portal.connect_sender("/shown").is_ok(), "and its sender");
    }

    /// The permit box's `answer`, the clipboard left unticked.
    fn answered(answer: crate::permit::Answer) -> crate::permit::RemoteAnswer {
        crate::permit::RemoteAnswer {
            answer,
            clipboard: false,
            prompts: false,
        }
    }

    fn never_asked(
        _: crate::permit::Kind,
        _: &str,
        _: crate::permit::Offers,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::RemoteAnswer {
        answered(crate::permit::Answer::Deny)
    }

    fn allowed(
        _: crate::permit::Kind,
        _: &str,
        _: crate::permit::Offers,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::RemoteAnswer {
        answered(crate::permit::Answer::Allow { remember: true })
    }

    fn allowed_once(
        _: crate::permit::Kind,
        _: &str,
        _: crate::permit::Offers,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::RemoteAnswer {
        answered(crate::permit::Answer::Allow { remember: false })
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Note {
        app_name: String,
        replaces_id: u32,
        summary: String,
        body: String,
        actions: Vec<String>,
        urgency: Option<u8>,
        desktop_entry: Option<String>,
        expire_timeout: i32,
    }

    type Noted = Arc<Mutex<Vec<Note>>>;
    type Closed = Arc<Mutex<Vec<u32>>>;

    struct FakeNotifications(Noted, Closed);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl FakeNotifications {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            app_name: String,
            replaces_id: u32,
            _app_icon: String,
            summary: String,
            body: String,
            actions: Vec<String>,
            hints: HashMap<String, OwnedVariant>,
            expire_timeout: i32,
        ) -> u32 {
            let mut noted = self.0.lock().unwrap();
            noted.push(Note {
                app_name,
                replaces_id,
                summary,
                body,
                actions,
                urgency: hints.get("urgency").and_then(|v| u8::try_from(v).ok()),
                desktop_entry: (hints.get("desktop-entry"))
                    .and_then(|v| String::try_from(v.try_clone().ok()?).ok()),
                expire_timeout,
            });
            match replaces_id {
                0 => 40 + noted.len() as u32,
                id => id,
            }
        }

        fn close_notification(&self, id: u32) {
            self.1.lock().unwrap().push(id);
        }
    }

    /// The portal's RemoteDesktop and ScreenCast with `ask` for its dialog, a notification server
    /// and a permission store holding `table`, on a private bus.
    struct Desk {
        _bus: crate::lockmode::tests::Bus,
        client: zbus::Connection,
        portal: zbus::Connection,
        fakes: zbus::Connection,
        sessions: Sessions,
        noted: Noted,
        closed: Closed,
        table: Rows,
        stops: crate::stops::Stops,
        forget: Forget,
        /// The apps whose grant [`ID`] was listed for a start.
        listed: Mutex<std::collections::HashSet<String>>,
        /// Each request on a keys object: opcode and body.
        keys_heard: KeysHeard,
        /// The data control requests the fake compositor heard: object, opcode and body.
        clipboard_heard: ClipboardHeard,
        /// The fake compositor's socket, for the data control events a test sends.
        compositor: Mutex<UnixStream>,
        /// The portal's `reprise_input_v1`.
        input: u32,
        lock: crate::inhibit::Shared,
    }

    type KeysHeard = Arc<Mutex<Vec<(u32, Vec<u8>)>>>;
    type ClipboardHeard = Arc<Mutex<Vec<(u32, u32, Vec<u8>)>>>;

    impl Desk {
        async fn on(bus: crate::lockmode::tests::Bus, ask: Ask, table: &[(&str, &str)]) -> Desk {
            Desk::at(10, bus, ask, table).await
        }

        /// As [`Desk::on`], with the compositor's `reprise_input_v1` at `version`.
        async fn at(
            version: u32,
            bus: crate::lockmode::tests::Bus,
            ask: Ask,
            table: &[(&str, &str)],
        ) -> Desk {
            let (ours, mut theirs) = UnixStream::pair().unwrap();
            let keys_heard = KeysHeard::default();
            let heard = keys_heard.clone();
            let clipboard_heard = ClipboardHeard::default();
            let clip_heard = clipboard_heard.clone();
            let compositor = Mutex::new(theirs.try_clone().unwrap());
            let lock = crate::inhibit::shared().0;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                const CREATE_KEYS: u32 = 4;
                const CREATE_APP_KEYS: u32 = 10;
                let bound = fake_compositor_with(&mut theirs, 2, version, true);
                tx.send(bound.input).unwrap();
                let (input, mut keys) = (bound.input, Vec::new());
                let mut clip = vec![bound.data_control];
                while let Ok((object, opcode, body)) = request(&mut theirs) {
                    if object == input && matches!(opcode, CREATE_KEYS | CREATE_APP_KEYS) {
                        keys.push(u32::from_ne_bytes(body[..4].try_into().unwrap()));
                    } else if keys.contains(&object) {
                        heard.lock().unwrap().push((opcode, body));
                    } else if clip.contains(&object) {
                        // The manager's create_data_source and get_data_device make objects.
                        if object == bound.data_control && opcode <= 1 {
                            clip.push(u32::from_ne_bytes(body[..4].try_into().unwrap()));
                        }
                        clip_heard.lock().unwrap().push((object, opcode, body));
                    } else {
                        crate::inputlink::tests::answer_sync(&mut theirs, object, opcode, &body);
                    }
                }
            });
            let (noted, closed) = (Noted::default(), Closed::default());
            let what = grant(DEVICE_KEYBOARD | DEVICE_POINTER, None);
            let rows = (table.iter()).map(|(app, id)| row(Kind::Control, id, app, ID, &what));
            let apps: Vec<&str> = table.iter().map(|(app, _)| *app).collect();
            let table: Rows = Arc::new(Mutex::new(rows.collect()));
            let fakes = zbus::connection::Builder::address(bus.1.as_str())
                .name("org.freedesktop.Notifications")
                .serve_at(
                    "/org/freedesktop/Notifications",
                    FakeNotifications(noted.clone(), closed.clone()),
                )
                .build()
                .await
                .unwrap();
            fakes
                .request_name("org.freedesktop.impl.portal.PermissionStore")
                .await
                .unwrap();
            reprisebus::testbus::serve(
                &fakes,
                "/org/freedesktop/impl/portal/PermissionStore",
                FakeStore(table.clone()),
            )
            .await;
            let client = crate::lockmode::tests::connect(&bus).await;
            let frontend = crate::Frontend::default();
            frontend.set(client.unique_name().map(|n| n.to_string()));
            let sessions = Sessions::default();
            let notices = crate::remotenotice::Notices::default();
            let link = link_on(ours);
            let input = rx.recv().unwrap();
            let stops = link.stops().clone();
            let (grants, mut keeper) = crate::grants::Grants::in_memory();
            for app in &apps {
                keeper.list(Kind::Control, app, ID);
            }
            let forget = Forget {
                grants: grants.clone(),
                sessions: sessions.clone(),
                stops: Some(stops.clone()),
                host_only: Default::default(),
            };
            let portal = zbus::connection::Builder::address(bus.1.as_str())
                .serve_at(
                    crate::PATH,
                    RemoteDesktop {
                        sessions: sessions.clone(),
                        link: Some(link.clone()),
                        frontend: frontend.clone(),
                        notices: notices.clone(),
                        ask,
                        screens: Arc::new(crate::LiveScreens),
                        grants: grants.clone(),
                    },
                )
                .serve_at(
                    crate::PATH,
                    crate::ScreenCast {
                        sessions: sessions.clone(),
                        source_types: crate::SOURCE_MONITOR | crate::SOURCE_WINDOW,
                        frontend: frontend.clone(),
                        link: None,
                        screens: Arc::new(crate::LiveScreens),
                        lock: lock.clone(),
                        grants,
                    },
                )
                .serve_at(
                    crate::PATH,
                    crate::clipboard::Clipboard {
                        sessions: sessions.clone(),
                        frontend: frontend.clone(),
                        lock: lock.clone(),
                    },
                )
                .build()
                .await
                .unwrap();
            let _ = frontend.conn.set(portal.clone());
            let watch = crate::remotenotice::watch(portal.clone(), forget.clone(), notices);
            zruntime::spawn(watch).detach();
            let follow = crate::follow_stops(portal.clone(), sessions.clone(), lock.clone(), link);
            zruntime::spawn(follow).detach();
            zruntime::spawn(keeper.run(portal.clone(), sessions.clone())).detach();
            Desk {
                _bus: bus,
                client,
                portal,
                fakes,
                sessions,
                noted,
                closed,
                table,
                stops,
                forget,
                listed: Mutex::new(apps.into_iter().map(String::from).collect()),
                keys_heard,
                clipboard_heard,
                compositor,
                input,
                lock,
            }
        }

        async fn call<B, R>(&self, method: &str, body: &B) -> R
        where
            B: serde::Serialize + zbus::zvariant::DynamicType,
            R: serde::de::DeserializeOwned + zbus::zvariant::Type,
        {
            self.call_on("RemoteDesktop", method, body).await
        }

        async fn call_on<B, R>(&self, iface: &str, method: &str, body: &B) -> R
        where
            B: serde::Serialize + zbus::zvariant::DynamicType,
            R: serde::de::DeserializeOwned + zbus::zvariant::Type,
        {
            (self.try_call(iface, method, body).await)
                .unwrap()
                .body()
                .deserialize()
                .unwrap()
        }

        async fn try_call<B>(
            &self,
            iface: &str,
            method: &str,
            body: &B,
        ) -> zbus::Result<zbus::Message>
        where
            B: serde::Serialize + zbus::zvariant::DynamicType,
        {
            let dest = self.portal.unique_name().unwrap().to_string();
            let iface = format!("org.freedesktop.impl.portal.{iface}");
            let iface = Some(iface.as_str());
            (self.client)
                .call_method(Some(dest.as_str()), crate::PATH, iface, method, body)
                .await
        }

        /// The keys object's requests, once `n` have come or after 5 s.
        async fn keys_heard(&self, n: usize) -> Vec<(u32, Vec<u8>)> {
            for _ in 0..500 {
                if self.keys_heard.lock().unwrap().len() >= n {
                    break;
                }
                async_io::Timer::after(Duration::from_millis(10)).await;
            }
            self.keys_heard.lock().unwrap().clone()
        }

        /// CreateSession, SelectDevices (with `restore` for a remembered grant) and Start for
        /// `app_id` as session `n`; Start's response code.
        async fn start(&self, n: u32, app_id: &str, restore: bool) -> u32 {
            let grant = restore.then(|| grant(3, None));
            let (handle, path) = self.select(n, app_id, grant.as_deref()).await;
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let (code, _): (u32, HashMap<String, OwnedVariant>) = self
                .call("Start", &(&handle, &path, app_id, "", &none))
                .await;
            code
        }

        /// CreateSession and SelectDevices with persist mode 2 and a token for `grant`, if
        /// any, for `app_id` as session `n`; the request and session paths.
        async fn select(
            &self,
            n: u32,
            app_id: &str,
            grant: Option<&str>,
        ) -> (ObjectPath<'static>, ObjectPath<'static>) {
            let session = format!("/org/freedesktop/portal/desktop/session/1_99/s{n}");
            let request = format!("/org/freedesktop/portal/desktop/request/1_99/r{n}");
            let handle = ObjectPath::try_from(request).unwrap();
            let path = ObjectPath::try_from(session).unwrap();
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let (code, _): (u32, HashMap<String, OwnedVariant>) = self
                .call("CreateSession", &(&handle, &path, app_id, &none))
                .await;
            assert_eq!(code, RESPONSE_OK);
            let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
            options.insert("types", Variant::U32(DEVICE_KEYBOARD | DEVICE_POINTER));
            options.insert("persist_mode", Variant::U32(2));
            if let Some(grant) = grant {
                if self.listed.lock().unwrap().insert(app_id.to_string()) {
                    self.forget.grants.list(Kind::Control, app_id, ID).await;
                }
                options.insert("restore_data", token(app_id, grant));
            }
            let (code, _): (u32, HashMap<String, OwnedVariant>) = self
                .call("SelectDevices", &(&handle, &path, app_id, &options))
                .await;
            assert_eq!(code, RESPONSE_OK);
            (handle, path)
        }

        /// Session `n`'s picture state: the target to restore and the persist mode the share
        /// picker sees.
        fn cast_state(&self, n: u32) -> (Option<Target>, u32) {
            let key = format!("/org/freedesktop/portal/desktop/session/1_99/s{n}");
            let map = self.sessions.lock().unwrap();
            let s = map.get(&key).and_then(SessionData::screencast).unwrap();
            let restore = s.restore.as_ref().map(|r| match r {
                crate::Restore::Remembered(t, _) => t.clone(),
                crate::Restore::Allowed(_) => panic!("control goes on with no share"),
            });
            (restore, s.persist_mode)
        }

        /// Close session `n` as the frontend does.
        async fn close(&self, n: u32) {
            let session = format!("/org/freedesktop/portal/desktop/session/1_99/s{n}");
            let dest = self.portal.unique_name().unwrap().to_string();
            let iface = Some("org.freedesktop.impl.portal.Session");
            (self.client)
                .call_method(Some(dest.as_str()), session.as_str(), iface, "Close", &())
                .await
                .unwrap();
        }

        /// Whether session `n` holds its balloon's id, within 5 s.
        async fn noticed(&self, n: u32) -> bool {
            let key = format!("/org/freedesktop/portal/desktop/session/1_99/s{n}");
            for _ in 0..500 {
                let held = (self.sessions.lock().unwrap().get_mut(&key))
                    .and_then(SessionData::remote_mut)
                    .is_some_and(|s| s.notice.is_some());
                if held {
                    return true;
                }
                async_io::Timer::after(Duration::from_millis(10)).await;
            }
            false
        }

        /// The balloons closed so far, once `n` have or after 5 s.
        async fn closes(&self, n: usize) -> Vec<u32> {
            for _ in 0..500 {
                if self.closed.lock().unwrap().len() >= n {
                    break;
                }
                async_io::Timer::after(Duration::from_millis(10)).await;
            }
            self.closed.lock().unwrap().clone()
        }

        fn session(&self, n: u32) -> Option<bool> {
            let key = format!("/org/freedesktop/portal/desktop/session/1_99/s{n}");
            let mut map = self.sessions.lock().unwrap();
            map.get_mut(&key)
                .and_then(SessionData::remote_mut)
                .map(|s| s.restored.is_some())
        }

        /// The balloons so far, once `n` have come or after 5 s.
        async fn balloons(&self, n: usize) -> Vec<Note> {
            for _ in 0..500 {
                if self.noted.lock().unwrap().len() >= n {
                    break;
                }
                async_io::Timer::after(Duration::from_millis(10)).await;
            }
            self.noted.lock().unwrap().clone()
        }
    }

    /// Critical and from Reprise, not the app, so neither the app's mute nor Do Not Disturb holds
    /// it, and it stays up past a lock for 30 s.
    fn controlled(app_id: &str) -> Note {
        Note {
            app_name: "Reprise".to_string(),
            replaces_id: 0,
            summary: format!("{app_id} is controlling this computer"),
            body: "You allowed this before and ticked Remember this choice.".to_string(),
            actions: vec!["forget".to_string(), "Stop and forget".to_string()],
            urgency: Some(2),
            desktop_entry: None,
            expire_timeout: 30_000,
        }
    }

    #[test]
    fn a_stop_ends_each_control_session_the_person_allowed_the_app() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::at(17, bus, allowed_once, &[]).await;
            let others = "org.example.B";
            for (n, app) in [(1, APP), (2, APP), (3, others), (4, APP)] {
                assert_eq!(desk.start(n, app, false).await, RESPONSE_OK);
            }
            desk.select(5, APP, None).await;
            let key = |n: u32| format!("/org/freedesktop/portal/desktop/session/1_99/s{n}");
            (desk.sessions.lock().unwrap().get_mut(&key(4)))
                .and_then(SessionData::remote_mut)
                .unwrap()
                .trusted = true;
            let compositor = desk.compositor.lock().unwrap().try_clone().unwrap();
            crate::sharetests::tell_stop(&compositor, desk.input, APP);
            for _ in 0..500 {
                if desk.session(1).is_none() {
                    break;
                }
                async_io::Timer::after(Duration::from_millis(10)).await;
            }
            let left: Vec<bool> = (1..=5).map(|n| desk.session(n).is_some()).collect();
            assert_eq!(
                left,
                [false, false, true, true, true],
                "another app's, the remote desktop server's and one not started yet go on"
            );
            assert!(desk.stops.asks(Kind::Control, APP));
        });
    }

    #[test]
    fn an_app_keeps_one_balloon_which_closes_with_its_last_session() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, never_asked, &[]).await;
            assert_eq!(desk.start(1, APP, true).await, RESPONSE_OK);
            assert!(desk.noticed(1).await);
            assert_eq!(desk.start(2, APP, true).await, RESPONSE_OK);
            assert!(desk.noticed(2).await);
            let second = Note {
                replaces_id: 41,
                ..controlled(APP)
            };
            assert_eq!(
                desk.balloons(2).await[1],
                second,
                "the restart reuses the balloon"
            );
            desk.close(1).await;
            async_io::Timer::after(Duration::from_millis(200)).await;
            let none: [u32; 0] = [];
            assert_eq!(
                *desk.closed.lock().unwrap(),
                none,
                "the second session still has it"
            );
            desk.close(2).await;
            assert_eq!(desk.closes(1).await, [41]);
        });
    }

    #[test]
    fn a_start_from_a_remembered_grant_shows_one_critical_balloon_from_reprise() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, never_asked, &[]).await;
            assert_eq!(desk.start(1, APP, true).await, RESPONSE_OK, "no dialog");
            assert_eq!(desk.balloons(1).await, [controlled(APP)]);
            async_io::Timer::after(Duration::from_millis(200)).await;
            assert_eq!(desk.noted.lock().unwrap().len(), 1, "exactly one balloon");
        });
    }

    #[test]
    fn a_start_the_dialog_allowed_shows_no_balloon() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, allowed, &[]).await;
            assert_eq!(desk.start(1, APP, false).await, RESPONSE_OK);
            let other = "org.example.Other";
            assert_eq!(desk.start(2, other, true).await, RESPONSE_OK);
            assert_eq!(
                desk.balloons(1).await,
                [controlled(other)],
                "only the remembered start shows a balloon"
            );
        });
    }

    #[test]
    fn stop_and_forget_ends_the_session_and_deletes_the_grant() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let other = "org.example.Other";
            let desk = Desk::on(bus, never_asked, &[(APP, "token-a"), (other, "token-b")]).await;
            assert_eq!(desk.start(1, APP, true).await, RESPONSE_OK);
            assert!(desk.noticed(1).await);
            assert_eq!(desk.start(3, APP, true).await, RESPONSE_OK);
            assert!(desk.noticed(3).await);
            let emitter = zbus::object_server::SignalEmitter::new(
                &desk.fakes,
                "/org/freedesktop/Notifications",
            )
            .unwrap();
            for _ in 0..500 {
                if desk.session(1).is_none() && desk.session(3).is_none() {
                    break;
                }
                // What the server sends for a button: the click, then the balloon closing.
                let server = "org.freedesktop.Notifications";
                let click = (41u32, "forget");
                (emitter.emit(server, "ActionInvoked", &click))
                    .await
                    .unwrap();
                (emitter.emit(server, "NotificationClosed", &(41u32, 2u32)))
                    .await
                    .unwrap();
                async_io::Timer::after(Duration::from_millis(10)).await;
            }
            assert_eq!(desk.session(1), None, "the session ended");
            assert_eq!(desk.session(3), None, "and every other session of the app");
            for _ in 0..500 {
                if desk.table.lock().unwrap().len() == 1 {
                    break;
                }
                async_io::Timer::after(Duration::from_millis(10)).await;
            }
            let left: Vec<String> = (desk.table.lock().unwrap().keys())
                .map(|(_, id)| id.clone())
                .collect();
            assert_eq!(left, ["token-b"], "only the app's own grant is deleted");
            assert_eq!(desk.start(2, APP, true).await, RESPONSE_CANCELLED);
            assert_eq!(
                desk.session(2),
                Some(false),
                "a token the frontend still holds restores nothing and the dialog asks"
            );
        });
    }

    #[test]
    fn a_remembered_grant_restores_its_screen_past_select_sources() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, never_asked, &[]).await;
            let screen = Target::Output("DP-1".into());
            let remembered = grant(DEVICE_KEYBOARD | DEVICE_POINTER, Some(&screen));
            let (handle, path) = desk.select(1, APP, Some(&remembered)).await;
            assert_eq!(desk.cast_state(1).0, Some(screen.clone()));
            let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
            options.insert("types", Variant::U32(crate::SOURCE_MONITOR));
            let (code, _): (u32, HashMap<String, OwnedVariant>) = desk
                .call_on(
                    "ScreenCast",
                    "SelectSources",
                    &(&handle, &path, APP, &options),
                )
                .await;
            assert_eq!(code, RESPONSE_OK);
            assert_eq!(
                desk.cast_state(1).0,
                Some(screen),
                "SelectSources without a token keeps the screen"
            );
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let (code, _): (u32, HashMap<String, OwnedVariant>) = desk
                .call("SelectDevices", &(&handle, &path, APP, &none))
                .await;
            assert_eq!(code, RESPONSE_OK);
            assert_eq!(
                desk.cast_state(1).0,
                None,
                "SelectDevices without one asks for all anew"
            );
        });
    }

    /// The screen a restored share's token names.
    const SHARED: &str = "DP-1";
    /// The X11 window Start names as the share picker's parent.
    const X11_PARENT: u32 = 0x3a0_0007;
    /// The window a test exports after Start, which ends the fake compositor's record.
    const LAST_EXPORT: u32 = 1;

    /// A desk of `outputs` for the first listing. Any later one, the share picker's own once its
    /// turn came, fails, so no picker window opens.
    struct FakeScreens {
        outputs: Vec<crate::wayland::OutputInfo>,
        listings: Mutex<u32>,
        casts: Mutex<Vec<Target>>,
        /// What the person does as the cast starts.
        meanwhile: Option<Box<dyn Fn() + Send + Sync>>,
    }

    impl crate::Screens for FakeScreens {
        fn list(&self, _: Option<&[String]>) -> Result<crate::Listed, String> {
            let mut listings = self.listings.lock().unwrap();
            *listings += 1;
            match *listings {
                1 => Ok((self.outputs.clone(), Vec::new())),
                _ => Err("the share picker lists the desk again".into()),
            }
        }

        fn windows(&self) -> Vec<reprisebus::tray::AppWindow> {
            Vec::new()
        }

        fn ask(
            &self,
            _: crate::picker::Turn<'static>,
            _: &str,
            _: Vec<crate::picker::Entry>,
            _: crate::Offer,
            _: Option<String>,
            _: Arc<AtomicBool>,
        ) -> Option<(Target, bool)> {
            unreachable!("the listing before the dialog fails")
        }

        fn cast(
            &self,
            target: Target,
            _: crate::cast::CursorMode,
            _: crate::cast::Capturer,
            _: String,
        ) -> Result<crate::cast::Cast, String> {
            self.casts.lock().unwrap().push(target.clone());
            if let Some(act) = &self.meanwhile {
                act();
            }
            Ok(crate::cast::Cast::idle(target, None, 7))
        }
    }

    /// `method` of `iface` called by `client` on `portal`: its response code.
    async fn code<B>(
        client: &zbus::Connection,
        portal: &zbus::Connection,
        iface: &str,
        method: &str,
        body: &B,
    ) -> u32
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let reply = crate::tests::call_portal(client, portal, iface, method, body).await;
        let (code, _): (u32, HashMap<String, OwnedVariant>) =
            reply.unwrap().body().deserialize().unwrap();
        code
    }

    /// Start through `iface`, ScreenCast or RemoteDesktop, with an X11 parent for a session whose
    /// token restores [`SHARED`], on a desk of `outputs`: Start's code, the listings, the targets
    /// cast and the windows exported to the compositor. None without a dbus-daemon.
    fn restored_start(iface: &str, outputs: &[&str]) -> Option<(u32, u32, Vec<Target>, Vec<u32>)> {
        Some(restored_start_with(iface, outputs, None)?.0)
    }

    /// As [`restored_start`], with `meanwhile` run as its cast starts; its Stops too.
    #[allow(clippy::type_complexity)]
    fn restored_start_with(
        iface: &str,
        outputs: &[&str],
        meanwhile: Option<fn(&crate::stops::Stops, &crate::grants::Grants)>,
    ) -> Option<((u32, u32, Vec<Target>, Vec<u32>), crate::stops::Stops)> {
        use crate::inputlink::tests::fake_x11_exports_until;
        let bus = crate::lockmode::tests::bus()?;
        let (ours, theirs) = UnixStream::pair().unwrap();
        let compositor = fake_x11_exports_until(theirs, LAST_EXPORT);
        let link = link_on(ours);
        let grants = crate::grants::Grants::alone();
        let screens = Arc::new(FakeScreens {
            outputs: (outputs.iter())
                .map(|name| crate::wayland::OutputInfo {
                    name: name.to_string(),
                    width: 1920,
                    height: 1080,
                    ..Default::default()
                })
                .collect(),
            listings: Mutex::default(),
            casts: Mutex::default(),
            meanwhile: meanwhile.map(|act| {
                let (stops, grants) = (link.stops().clone(), grants.clone());
                Box::new(move || act(&stops, &grants)) as Box<dyn Fn() + Send + Sync>
            }),
        });
        let started = zbus::block_on(async {
            let client = crate::lockmode::tests::connect(&bus).await;
            let frontend = crate::Frontend::default();
            frontend.set(client.unique_name().map(|n| n.to_string()));
            let sessions = Sessions::default();
            for kind in Kind::ALL {
                grants.list(kind, APP, ID).await;
            }
            let portal = zbus::connection::Builder::address(bus.1.as_str())
                .serve_at(
                    crate::PATH,
                    RemoteDesktop {
                        sessions: sessions.clone(),
                        link: Some(link.clone()),
                        frontend: frontend.clone(),
                        notices: Default::default(),
                        ask: never_asked,
                        screens: screens.clone(),
                        grants: grants.clone(),
                    },
                )
                .serve_at(
                    crate::PATH,
                    crate::ScreenCast {
                        sessions,
                        source_types: crate::SOURCE_MONITOR,
                        frontend: frontend.clone(),
                        link: Some(link.clone()),
                        screens: screens.clone(),
                        lock: crate::inhibit::shared().0,
                        grants,
                    },
                )
                .build()
                .await
                .unwrap();
            let _ = frontend.conn.set(portal.clone());
            // The parent is exported only for a request handle under a caller on the bus.
            let sender = client.unique_name().unwrap().trim_start_matches(':');
            let handle = format!("{}{}/r1", crate::REQUEST_PREFIX, sender.replace('.', "_"));
            let handle = ObjectPath::try_from(handle).unwrap();
            let path = session_path(1);
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let screen = Target::Output(SHARED.into());
            let body = (&handle, &path, APP, &none);
            let created = code(&client, &portal, iface, "CreateSession", &body);
            assert_eq!(created.await, RESPONSE_OK);
            let mut sources: HashMap<&str, Variant<'_>> = HashMap::new();
            sources.insert("types", Variant::U32(crate::SOURCE_MONITOR));
            if iface == "RemoteDesktop" {
                let both = DEVICE_KEYBOARD | DEVICE_POINTER;
                let mut devices: HashMap<&str, Variant<'_>> = HashMap::new();
                devices.insert("types", Variant::U32(both));
                devices.insert("persist_mode", Variant::U32(2));
                devices.insert("restore_data", token(APP, &grant(both, Some(&screen))));
                let body = (&handle, &path, APP, &devices);
                let selected = code(&client, &portal, iface, "SelectDevices", &body);
                assert_eq!(selected.await, RESPONSE_OK);
            } else {
                sources.insert("persist_mode", Variant::U32(2));
                let grant = crate::lastpick::encode(&screen);
                sources.insert("restore_data", token(APP, &grant));
            }
            let body = (&handle, &path, APP, &sources);
            let selected = code(&client, &portal, "ScreenCast", "SelectSources", &body);
            assert_eq!(selected.await, RESPONSE_OK);
            let parent = format!("x11:{X11_PARENT:x}");
            let body = (&handle, &path, APP, parent.as_str(), &none);
            code(&client, &portal, iface, "Start", &body).await
        });
        let _last = link.export_x11(LAST_EXPORT, std::process::id());
        let exported = compositor.join().unwrap();
        let listings = *screens.listings.lock().unwrap();
        let casts = screens.casts.lock().unwrap().clone();
        let stops = link.stops().clone();
        Some(((started, listings, casts, exported), stops))
    }

    #[test]
    fn a_stop_on_the_way_of_a_remembered_start_refuses_it_and_keeps_the_permission() {
        let screen = Target::Output(SHARED.into());
        let whole = grant(DEVICE_KEYBOARD | DEVICE_POINTER, Some(&screen));
        for (iface, kind, kept) in [
            ("ScreenCast", Kind::Screen, crate::lastpick::encode(&screen)),
            ("RemoteDesktop", Kind::Control, whole),
        ] {
            let stop = Some((|s, _| s.stop(APP)) as fn(&crate::stops::Stops, &_));
            let Some((went, stops)) = restored_start_with(iface, &[SHARED], stop) else {
                return;
            };
            assert_eq!(went.0, RESPONSE_CANCELLED, "{iface}");
            assert!(stops.asks(kind, APP), "{iface}");
            assert_eq!(stops.held(kind, APP), Some(kept), "{iface}");
        }
    }

    #[test]
    fn a_forget_on_the_way_of_a_remembered_start_refuses_it_and_keeps_nothing() {
        for (iface, kind) in [
            ("ScreenCast", Kind::Screen),
            ("RemoteDesktop", Kind::Control),
        ] {
            let forget = |kind| match kind {
                Kind::Screen => |_: &_, g: &crate::grants::Grants| {
                    zbus::block_on(g.revoke(Kind::Screen, APP));
                },
                Kind::Control => |_: &_, g: &crate::grants::Grants| {
                    zbus::block_on(g.revoke(Kind::Control, APP));
                },
            };
            let forget = Some(forget(kind) as fn(&crate::stops::Stops, &_));
            let Some((went, stops)) = restored_start_with(iface, &[SHARED], forget) else {
                return;
            };
            assert_eq!(went.0, RESPONSE_CANCELLED, "{iface}");
            assert_eq!(stops.held(kind, APP), None, "{iface}");
        }
    }

    /// A restored share whose screen is still there casts it with no picker, so its X11 parent is
    /// never exported; one whose screen is gone falls back to the picker, which exports it.
    fn restored_start_skips_the_picker_only_while_its_screen_is_there(iface: &str) {
        let Some(there) = restored_start(iface, &[SHARED, "DP-2"]) else {
            eprintln!("no dbus-daemon; skipped");
            return;
        };
        let screen = Target::Output(SHARED.into());
        assert_eq!(
            there,
            (RESPONSE_OK, 1, vec![screen], vec![LAST_EXPORT]),
            "{iface}: the restored screen is cast after one listing and no window is exported"
        );
        let gone = restored_start(iface, &["DP-2"]).unwrap();
        assert_eq!(
            gone,
            (RESPONSE_OTHER, 2, Vec::new(), vec![X11_PARENT, LAST_EXPORT]),
            "{iface}: the picker's parent is exported and the picker lists the desk again"
        );
    }

    #[test]
    fn a_restored_screencast_start_skips_the_picker_only_while_its_screen_is_there() {
        restored_start_skips_the_picker_only_while_its_screen_is_there("ScreenCast");
    }

    #[test]
    fn a_restored_remote_desktop_start_skips_the_picker_only_while_its_screen_is_there() {
        restored_start_skips_the_picker_only_while_its_screen_is_there("RemoteDesktop");
    }

    #[test]
    fn the_share_picker_offers_remember_when_the_grant_is_remembered() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, allowed, &[]).await;
            assert_eq!(desk.start(1, APP, false).await, RESPONSE_OK);
            assert_eq!(desk.cast_state(1).1, 2, "Remember ticked in the dialog");
            assert_eq!(desk.start(2, APP, true).await, RESPONSE_OK);
            assert_eq!(desk.cast_state(2).1, 2, "a restored grant");
            let desk_once =
                Desk::on(crate::lockmode::tests::bus().unwrap(), allowed_once, &[]).await;
            assert_eq!(desk_once.start(1, APP, false).await, RESPONSE_OK);
            assert_eq!(desk_once.cast_state(1).1, 0, "allowed without Remember");
        });
    }

    fn error_name(r: zbus::Result<zbus::Message>) -> String {
        match r {
            Err(zbus::Error::FDO(e)) => zbus::DBusError::name(&*e).to_string(),
            other => panic!("expected a D-Bus error, got {other:?}"),
        }
    }

    #[test]
    fn a_granted_pointer_moves_clicks_and_scrolls_through_notify() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::at(12, bus, allowed, &[]).await;
            assert_eq!(desk.start(1, APP, false).await, RESPONSE_OK);
            let s =
                ObjectPath::try_from("/org/freedesktop/portal/desktop/session/1_99/s1").unwrap();
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let rd = "RemoteDesktop";
            let calls = [
                desk.try_call(rd, "NotifyPointerMotion", &(&s, &none, 1.5f64, -2.0f64))
                    .await,
                desk.try_call(rd, "NotifyPointerButton", &(&s, &none, 0x110i32, 1u32))
                    .await,
                desk.try_call(rd, "NotifyPointerAxis", &(&s, &none, 0.0f64, 10.0f64))
                    .await,
                desk.try_call(rd, "NotifyPointerAxisDiscrete", &(&s, &none, 1u32, -1i32))
                    .await,
            ];
            assert!(calls.iter().all(Result::is_ok), "{calls:?}");
            let words = |ws: &[i32]| ws.iter().flat_map(|w| w.to_ne_bytes()).collect::<Vec<u8>>();
            assert_eq!(
                desk.keys_heard(4).await,
                [
                    (3, words(&[384, -512])),
                    (5, words(&[0x110, 1])),
                    (6, words(&[0, 2560])),
                    (7, words(&[1, -1])),
                ],
                "motion, button, axis and wheel on the keys object"
            );
            let absolute = (&s, &none, 77u32, 10.0f64, 10.0f64);
            let r = desk
                .try_call(rd, "NotifyPointerMotionAbsolute", &absolute)
                .await;
            assert_eq!(
                error_name(r),
                "org.freedesktop.DBus.Error.InvalidArgs",
                "no such stream"
            );
            let key = s.to_string();
            (desk.sessions.lock().unwrap().get_mut(&key))
                .and_then(SessionData::remote_mut)
                .unwrap()
                .devices = DEVICE_KEYBOARD;
            let r = desk
                .try_call(rd, "NotifyPointerMotion", &(&s, &none, 1.0f64, 1.0f64))
                .await;
            assert_eq!(
                error_name(r),
                "org.freedesktop.DBus.Error.Failed",
                "keyboard only"
            );
        });
    }

    #[test]
    fn before_v12_notify_pointer_is_not_supported() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::at(11, bus, allowed, &[]).await;
            assert_eq!(desk.start(1, APP, false).await, RESPONSE_OK);
            let s =
                ObjectPath::try_from("/org/freedesktop/portal/desktop/session/1_99/s1").unwrap();
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let motion = (&s, &none, 1.0f64, 1.0f64);
            let r = desk
                .try_call("RemoteDesktop", "NotifyPointerMotion", &motion)
                .await;
            assert_eq!(error_name(r), "org.freedesktop.DBus.Error.NotSupported");
        });
    }

    fn token(app_id: &str, grant: &str) -> Variant<'static> {
        Variant::from(kept_data(app_id, ID, grant))
    }

    fn our_mask(v: &Variant<'_>, app_id: &str) -> Option<(u32, Option<Target>)> {
        our_grant(v, app_id).map(|g| (g.mask, g.target))
    }

    #[test]
    fn only_our_own_restore_data_skips_the_dialog() {
        let ours = token(APP, &grant(DEVICE_POINTER, None));
        assert_eq!(our_mask(&ours, APP), Some((DEVICE_POINTER, None)));
        let unasked = Variant::from((
            RESTORE_VENDOR.to_string(),
            2u32,
            Variant::from(format!("{RESTORE_TAG}:{DEVICE_POINTER}"))
                .try_to_owned()
                .unwrap(),
        ));
        assert_eq!(our_mask(&unasked, APP), None);
        let theirs = Variant::from((
            "someone-else".to_string(),
            crate::RESTORE_VERSION,
            Variant::from(RESTORE_TAG).try_to_owned().unwrap(),
        ));
        assert_eq!(our_mask(&theirs, APP), None);
        assert_eq!(our_mask(&token(APP, "output:Virtual-1"), APP), None);
        assert_eq!(our_mask(&token(APP, "allowed:5e1f"), APP), None);
    }

    #[test]
    fn a_grant_restores_only_for_the_app_it_was_issued_to() {
        let ours = token(APP, &grant(DEVICE_KEYBOARD, None));
        assert_eq!(our_mask(&ours, APP), Some((DEVICE_KEYBOARD, None)));
        assert_eq!(our_mask(&ours, "org.example.Other"), None);
        assert_eq!(our_mask(&ours, ""), None);
    }

    #[test]
    fn a_grant_carries_the_clipboard_only_when_it_was_shared() {
        let shared = grant(DEVICE_POINTER | GRANT_CLIPBOARD, None);
        assert_eq!(
            parse_grant(&shared),
            Some((DEVICE_POINTER | GRANT_CLIPBOARD, None))
        );
        assert_eq!(
            parse_grant(&grant(DEVICE_POINTER, None)),
            Some((DEVICE_POINTER, None))
        );
        assert_eq!(
            parse_grant("remote-desktop:1027"),
            Some((3, None)),
            "unknown bits drop"
        );
    }

    #[test]
    fn a_grant_carries_the_leave_to_answer_prompts_only_when_it_was_given() {
        for (mask, kept) in [
            (DEVICE_POINTER, DEVICE_POINTER),
            (
                DEVICE_POINTER | GRANT_CLIPBOARD,
                DEVICE_POINTER | GRANT_CLIPBOARD,
            ),
            (
                DEVICE_POINTER | GRANT_PROMPTS,
                DEVICE_POINTER | GRANT_PROMPTS,
            ),
            (DEVICE_POINTER | 1 << 10, DEVICE_POINTER),
        ] {
            let token = token(APP, &grant(mask, None));
            assert_eq!(our_mask(&token, APP), Some((kept, None)), "{mask}");
            assert_eq!(our_mask(&token, "org.example.Other"), None, "{mask}");
        }
    }

    /// `answer_prompts` on a keys object, letting the session or not.
    fn answer_prompts(allow: u32) -> (u32, Vec<u8>) {
        (8, allow.to_ne_bytes().to_vec())
    }

    /// The offers of each permit box [`ticked`] answered, by app.
    static TICKED_OFFERS: Mutex<Vec<(String, crate::permit::Offers)>> = Mutex::new(Vec::new());

    /// The permit box with every check box ticked, offered or not.
    fn ticked(
        _: crate::permit::Kind,
        app_id: &str,
        offers: crate::permit::Offers,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::RemoteAnswer {
        (TICKED_OFFERS.lock().unwrap()).push((app_id.to_string(), offers));
        crate::permit::RemoteAnswer {
            answer: crate::permit::Answer::Allow { remember: true },
            clipboard: false,
            prompts: true,
        }
    }

    /// Session `n`'s Start for `app`, from a token for `mask` if any: the mask of the grant kept
    /// after it.
    async fn kept_mask(desk: &Desk, n: u32, app: &str, mask: Option<u32>) -> Option<u32> {
        let (request, path) = (desk.select(n, app, mask.map(|m| grant(m, None)).as_deref())).await;
        let none: HashMap<&str, Variant<'_>> = HashMap::new();
        let body = (&request, &path, app, "", &none);
        let (code, results): (u32, HashMap<String, OwnedVariant>) = desk.call("Start", &body).await;
        assert_eq!(code, RESPONSE_OK, "{app}");
        our_grant(results.get("restore_data")?, app).map(|g| g.mask)
    }

    const BOTH: u32 = DEVICE_KEYBOARD | DEVICE_POINTER;

    #[test]
    fn a_ticked_choice_reaches_the_compositor_and_the_grant() {
        for (version, app, may) in [
            (18, "org.example.Ticked", true),
            (17, "org.example.TickedOld", false),
            (18, "", false),
        ] {
            let Some(bus) = crate::lockmode::tests::bus() else {
                return;
            };
            zbus::block_on(async {
                let desk = Desk::at(version, bus, ticked, &[]).await;
                let kept = kept_mask(&desk, 1, app, None).await.unwrap();
                let bit = if may { GRANT_PROMPTS } else { 0 };
                assert_eq!(kept, BOTH | bit, "v{version} {app:?}");
                let offered: Vec<bool> = (TICKED_OFFERS.lock().unwrap().iter())
                    .filter(|(a, _)| a == app)
                    .map(|(_, o)| o.prompts)
                    .collect();
                assert_eq!(offered, [may], "v{version} {app:?}");
                let path = session_path(1);
                let none: HashMap<&str, Variant<'_>> = HashMap::new();
                let key = (&path, &none, 30i32, 1u32);
                let () = desk.call("NotifyKeyboardKeycode", &key).await;
                let heard = desk.keys_heard(1 + usize::from(may)).await;
                assert_eq!(heard[0] == answer_prompts(1), may, "v{version} {app:?}");
            });
        }
    }

    #[test]
    fn a_remembered_grant_answers_prompts_as_it_was_ticked_and_its_balloon_says_so() {
        for may in [false, true] {
            let Some(bus) = crate::lockmode::tests::bus() else {
                return;
            };
            zbus::block_on(async {
                let desk = Desk::at(18, bus, never_asked, &[]).await;
                let mask = BOTH | if may { GRANT_PROMPTS } else { 0 };
                assert_eq!(kept_mask(&desk, 1, APP, Some(mask)).await, Some(mask));
                let more = " It can also answer permission prompts.";
                let mut note = controlled(APP);
                if may {
                    note.body.push_str(more);
                    assert_eq!(desk.keys_heard(1).await, [answer_prompts(1)]);
                }
                assert_eq!(desk.balloons(1).await, [note], "{may}");
                assert_eq!(desk.keys_heard.lock().unwrap().len(), usize::from(may));
            });
        }
    }

    #[test]
    fn an_older_compositor_lets_no_remembered_grant_answer_and_leaves_it_as_it_was() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::at(17, bus, never_asked, &[]).await;
            let mask = BOTH | GRANT_PROMPTS;
            assert_eq!(kept_mask(&desk, 1, APP, Some(mask)).await, Some(mask));
            assert_eq!(desk.balloons(1).await, [controlled(APP)]);
            assert!(
                !desk
                    .sessions
                    .lock()
                    .unwrap()
                    .values_mut()
                    .any(|s| s.remote_mut().is_some_and(|s| s.prompts))
            );
        });
    }

    const FORGOTTEN: &str = "org.example.Forgotten";

    #[test]
    fn a_grant_that_leaves_the_store_takes_the_leave_from_its_apps_running_session() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::at(18, bus, never_asked, &[]).await;
            let mask = BOTH | GRANT_PROMPTS;
            kept_mask(&desk, 1, FORGOTTEN, Some(mask)).await;
            assert_eq!(desk.keys_heard(1).await, [answer_prompts(1)]);
            let changed = async |table: &str, app: &str, deleted: bool, holds: bool| {
                let data = token(app, &grant(mask, None));
                let apps: HashMap<&str, Vec<&str>> =
                    holds.then_some((app, vec!["yes"])).into_iter().collect();
                let body = (table, "token", deleted, data, apps);
                let store = "org.freedesktop.impl.portal.PermissionStore";
                let path = "/org/freedesktop/impl/portal/PermissionStore";
                let sent = desk
                    .fakes
                    .emit_signal(None::<&str>, path, store, "Changed", &body);
                sent.await.unwrap();
            };
            changed("remote-desktop", "org.example.Other", true, false).await;
            changed("screencast", FORGOTTEN, true, false).await;
            changed("remote-desktop", FORGOTTEN, false, true).await;
            async_io::Timer::after(Duration::from_millis(200)).await;
            assert_eq!(desk.keys_heard(1).await.len(), 1, "another grant's changes");
            changed("remote-desktop", FORGOTTEN, true, false).await;
            let heard = desk.keys_heard(2).await;
            assert_eq!(heard, [answer_prompts(1), answer_prompts(0)]);
            let mut sessions = desk.sessions.lock().unwrap();
            let s = sessions
                .values_mut()
                .next()
                .and_then(SessionData::remote_mut);
            let s = s.expect("the session goes on");
            assert!(s.started() && !s.prompts, "a later ConnectToEIS gets none");
        });
    }

    const STOPPED_PROMPTS: &str = "org.example.StoppedPrompts";

    #[test]
    fn a_stop_lets_the_leave_to_answer_prompts_go() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::at(18, bus, allowed, &[]).await;
            let app = STOPPED_PROMPTS;
            desk.stops.stop(app);
            let kept = kept_mask(&desk, 1, app, Some(BOTH | GRANT_PROMPTS)).await;
            assert_eq!(kept, Some(BOTH), "allowed again without the tick");
            assert_eq!(desk.keys_heard.lock().unwrap().len(), 0);
        });
    }

    #[test]
    fn a_grant_carries_the_picture_it_was_remembered_with() {
        let screen = Target::Output("DP-1".into());
        let both = grant(DEVICE_KEYBOARD | DEVICE_POINTER, Some(&screen));
        assert_eq!(
            parse_grant(&both),
            Some((DEVICE_KEYBOARD | DEVICE_POINTER, Some(screen)))
        );
        assert_eq!(
            parse_grant(&grant(DEVICE_POINTER, None)),
            Some((DEVICE_POINTER, None))
        );
        assert_eq!(parse_grant("output:DP-1"), None);
        assert_eq!(parse_grant("remote-desktop:3;junk"), None);
    }

    /// The user manager, answering GetUnit (no such unit) once the test opens its gate.
    struct HeldManager(&'static crate::tests::Gate);

    #[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
    impl HeldManager {
        async fn get_unit(&self, _unit: String) -> zbus::fdo::Result<zbus::OwnedObjectPath> {
            let gate = self.0;
            blocking::unblock(move || gate.wait()).await;
            Err(zbus::fdo::Error::Failed("no such unit".into()))
        }
    }

    /// CreateSession, SelectDevices (with a remembered grant when `restore`) and Start on a
    /// session `desk`'s client made, so Start finds its pid and asks the user manager, which
    /// holds its answer on `gate`; the Close comes meanwhile. Start's code, the session's key and
    /// whether the Request is still served.
    async fn start_closed_during_the_units(
        desk: &Desk,
        gate: &'static crate::tests::Gate,
        restore: bool,
    ) -> (u32, String, bool) {
        let manager = "org.freedesktop.systemd1";
        desk.fakes.request_name(manager).await.unwrap();
        let held = HeldManager(gate);
        reprisebus::testbus::serve(&desk.fakes, "/org/freedesktop/systemd1", held).await;
        let sender = desk.client.unique_name().unwrap();
        let sender = sender.trim_start_matches(':').replace('.', "_");
        let session = format!("/org/freedesktop/portal/desktop/session/{sender}/held");
        let handle = format!("/org/freedesktop/portal/desktop/request/{sender}/held");
        let (path, request) = (
            ObjectPath::try_from(session.as_str()).unwrap(),
            ObjectPath::try_from(handle.as_str()).unwrap(),
        );
        let none: HashMap<&str, Variant<'_>> = HashMap::new();
        let (code, _): (u32, HashMap<String, OwnedVariant>) = desk
            .call("CreateSession", &(&request, &path, APP, &none))
            .await;
        assert_eq!(code, RESPONSE_OK);
        let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
        options.insert("types", Variant::U32(DEVICE_KEYBOARD | DEVICE_POINTER));
        if restore {
            options.insert("restore_data", token(APP, &grant(3, None)));
        }
        let (code, _): (u32, HashMap<String, OwnedVariant>) = desk
            .call("SelectDevices", &(&request, &path, APP, &options))
            .await;
        assert_eq!(code, RESPONSE_OK);
        let body = (&request, &path, APP, "", &none);
        let start = desk.call::<_, (u32, HashMap<String, OwnedVariant>)>("Start", &body);
        let close = async {
            assert!(gate.reached().await, "Start asks the user manager");
            let closed = crate::tests::close_request(&desk.client, &desk.portal, &handle);
            let closed = closed.await;
            gate.open();
            closed
        };
        let ((code, _), closed) = futures_lite::future::zip(start, close).await;
        assert!(closed.is_ok(), "the Close is answered: {closed:?}");
        let served = crate::tests::request_served(&desk.portal, &handle).await;
        (code, session, served)
    }

    static UNITS: crate::tests::Gate = crate::tests::Gate::new();
    static ASKED_AFTER_UNITS: AtomicBool = AtomicBool::new(false);

    fn noted_allowed(
        _: crate::permit::Kind,
        _: &str,
        _: crate::permit::Offers,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::RemoteAnswer {
        ASKED_AFTER_UNITS.store(true, std::sync::atomic::Ordering::SeqCst);
        answered(crate::permit::Answer::Allow { remember: false })
    }

    #[test]
    fn a_close_while_start_reads_the_units_shows_no_box_and_answers_cancelled() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, noted_allowed, &[]).await;
            let (code, _, served) = start_closed_during_the_units(&desk, &UNITS, false).await;
            assert_eq!(code, RESPONSE_CANCELLED);
            assert!(
                !ASKED_AFTER_UNITS.load(std::sync::atomic::Ordering::SeqCst),
                "no box"
            );
            assert!(!served, "no Request object stays behind");
        });
    }

    static REMEMBERED_UNITS: crate::tests::Gate = crate::tests::Gate::new();

    #[test]
    fn a_close_before_a_remembered_start_is_granted_grants_nothing() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, never_asked, &[]).await;
            let (code, key, served) =
                start_closed_during_the_units(&desk, &REMEMBERED_UNITS, true).await;
            assert_eq!(code, RESPONSE_CANCELLED);
            let granted = (desk.sessions.lock().unwrap().get_mut(&key))
                .and_then(SessionData::remote_mut)
                .map(|s| (s.granted, s.keys.is_some()));
            assert_eq!(granted, Some((false, false)), "not granted, no keys object");
            async_io::Timer::after(Duration::from_millis(200)).await;
            assert!(desk.noted.lock().unwrap().is_empty(), "no balloon");
            assert!(!served, "no Request object stays behind");
        });
    }

    const STOPPED: &str = "org.example.Stopped";
    /// What each permit box for [`STOPPED`] offered.
    static STOPPED_OFFERS: Mutex<Vec<crate::permit::Offers>> = Mutex::new(Vec::new());

    /// The permit box: dismissed the first time, then allowed with Remember.
    fn dismissed_then_allowed(
        _: crate::permit::Kind,
        _: &str,
        offers: crate::permit::Offers,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::RemoteAnswer {
        let mut asked = STOPPED_OFFERS.lock().unwrap();
        asked.push(offers);
        answered(match asked.len() {
            1 => crate::permit::Answer::Dismissed,
            _ => crate::permit::Answer::Allow { remember: true },
        })
    }

    #[test]
    fn a_stop_makes_the_next_remembered_control_ask_and_an_allow_brings_the_grant_back() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, dismissed_then_allowed, &[]).await;
            let remembered = grant(DEVICE_POINTER | GRANT_CLIPBOARD, None);
            let start = async |n, token: bool| {
                let token = token.then_some(remembered.as_str());
                let (request, path) = desk.select(n, STOPPED, token).await;
                let none: HashMap<&str, Variant<'_>> = HashMap::new();
                let body = (&request, &path, STOPPED, "", &none);
                let (code, mut results): (u32, HashMap<String, OwnedVariant>) =
                    desk.call("Start", &body).await;
                let token = results.remove("restore_data");
                let kept = token.as_ref().and_then(|t| our_mask(t, STOPPED));
                (code, kept)
            };
            let asked = || STOPPED_OFFERS.lock().unwrap().len();
            let whole = Some((DEVICE_POINTER | GRANT_CLIPBOARD, None));
            // The frontend dropped the token as the refused start used it, so the third one has none.
            // Its box says nothing of the clipboard, so neither does its grant.
            let unshared = Some((DEVICE_KEYBOARD | DEVICE_POINTER, None));
            assert_eq!(start(1, true).await, (RESPONSE_OK, whole.clone()));
            assert_eq!(asked(), 0);
            desk.stops.stop(STOPPED);
            assert_eq!(start(2, true).await, (RESPONSE_CANCELLED, None));
            assert_eq!(start(3, false).await, (RESPONSE_OK, unshared));
            let offers = crate::permit::Offers {
                remember: Some(true),
                clipboard: None,
                prompts: false,
            };
            assert_eq!(*STOPPED_OFFERS.lock().unwrap(), [offers; 2]);
            assert_eq!(start(4, true).await, (RESPONSE_OK, whole));
            assert_eq!(asked(), 2, "remembered as before");
        });
    }

    #[test]
    fn a_control_allowed_without_remember_leaves_the_apps_other_permissions_asking() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, allowed_once, &[]).await;
            desk.stops.stop(APP);
            assert_eq!(desk.start(1, APP, true).await, RESPONSE_OK);
            assert!(desk.stops.asks(Kind::Control, APP));
            let held = desk.stops.held(Kind::Control, APP);
            assert_eq!(held, None, "not to be remembered any more");
        });
    }

    /// What each box [`dismissed`] offered.
    static DISMISSED_OFFERS: Mutex<Vec<crate::permit::Offers>> = Mutex::new(Vec::new());

    /// The permit box, dismissed.
    fn dismissed(
        _: crate::permit::Kind,
        _: &str,
        offers: crate::permit::Offers,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::RemoteAnswer {
        DISMISSED_OFFERS.lock().unwrap().push(offers);
        answered(crate::permit::Answer::Dismissed)
    }

    #[test]
    fn a_held_grant_ticks_the_clipboard_only_with_its_token_and_goes_as_the_app_is_forgotten() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, dismissed, &[]).await;
            let screen = Target::Output(SHARED.into());
            let remembered = grant(DEVICE_POINTER | GRANT_CLIPBOARD, Some(&screen));
            let offered = async |n, token: Option<&str>| {
                let (request, path) = desk.select(n, APP, token).await;
                desk.request_clipboard(n).await.unwrap();
                let none: HashMap<&str, Variant<'_>> = HashMap::new();
                let body = (&request, &path, APP, "", &none);
                let (code, _): (u32, HashMap<String, OwnedVariant>) =
                    desk.call("Start", &body).await;
                assert_eq!(code, RESPONSE_CANCELLED);
                let last = DISMISSED_OFFERS.lock().unwrap().pop().unwrap();
                (last.remember, last.clipboard)
            };
            desk.stops.stop(APP);
            let token = Some(remembered.as_str());
            assert_eq!(offered(1, token).await, (Some(true), Some(true)));
            assert_eq!(offered(2, None).await, (Some(true), Some(false)));
            assert_eq!(
                desk.stops.held(Kind::Control, APP),
                Some(remembered.clone())
            );
            let forgot = desk.forget.forget(&desk.portal, Kind::Control, APP).await;
            forgot.unwrap();
            assert_eq!(offered(3, token).await, (Some(false), Some(false)));
            assert_eq!(desk.stops.held(Kind::Control, APP), None, "its screen too");
        });
    }

    static FIRST_BOX: crate::tests::Gate = crate::tests::Gate::new();

    /// The permit box, answering Allow once the test opens [`FIRST_BOX`].
    fn allowed_when_opened(
        _: crate::permit::Kind,
        _: &str,
        _: crate::permit::Offers,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::RemoteAnswer {
        FIRST_BOX.wait();
        answered(crate::permit::Answer::Allow { remember: false })
    }

    #[test]
    fn a_close_that_comes_as_the_first_box_is_answered_keeps_the_share_picker_away() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, allowed_when_opened, &[]).await;
            let (request, path) = desk.select(1, APP, None).await;
            let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
            options.insert("types", Variant::U32(crate::SOURCE_MONITOR));
            let (code, _): (u32, HashMap<String, OwnedVariant>) = desk
                .call_on(
                    "ScreenCast",
                    "SelectSources",
                    &(&request, &path, APP, &options),
                )
                .await;
            assert_eq!(code, RESPONSE_OK);
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let body = (&request, &path, APP, "", &none);
            let start = desk.call::<_, (u32, HashMap<String, OwnedVariant>)>("Start", &body);
            let close = async {
                assert!(FIRST_BOX.reached().await, "the permit box is up");
                let closed =
                    crate::tests::close_request(&desk.client, &desk.portal, request.as_str());
                let closed = closed.await;
                FIRST_BOX.open();
                closed
            };
            let ((code, _), closed) = futures_lite::future::zip(start, close).await;
            assert!(closed.is_ok(), "the Close is answered: {closed:?}");
            assert_eq!(code, RESPONSE_CANCELLED, "no share picker after the Close");
            assert!(
                !crate::tests::request_served(&desk.portal, request.as_str()).await,
                "no Request object stays behind"
            );
        });
    }

    const SHARING: &str = "org.example.Sharing";
    /// Another app that ticks "Share the clipboard", so tests in parallel record apart.
    const SHARING_TOO: &str = "org.example.Sharing.Too";
    /// Each app the permit box was shown for, and whether it offered "Share the clipboard".
    static CLIPBOARD_OFFERED: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());

    /// The permit box: Allow, with "Share the clipboard" ticked for [`SHARING`] and
    /// [`SHARING_TOO`] alone.
    fn allowed_sharing(
        _: crate::permit::Kind,
        app_id: &str,
        offers: crate::permit::Offers,
        _: Option<String>,
        _: Arc<AtomicBool>,
    ) -> crate::permit::RemoteAnswer {
        (CLIPBOARD_OFFERED.lock().unwrap()).push((app_id.to_string(), offers.clipboard.is_some()));
        crate::permit::RemoteAnswer {
            answer: crate::permit::Answer::Allow { remember: false },
            clipboard: [SHARING, SHARING_TOO].contains(&app_id),
            prompts: false,
        }
    }

    fn session_path(n: u32) -> ObjectPath<'static> {
        ObjectPath::try_from(format!("/org/freedesktop/portal/desktop/session/1_99/s{n}")).unwrap()
    }

    impl Desk {
        async fn clipboard(
            &self,
            method: &str,
            body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
        ) -> zbus::Result<zbus::Message> {
            self.try_call("Clipboard", method, body).await
        }

        async fn request_clipboard(&self, n: u32) -> zbus::Result<zbus::Message> {
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            self.clipboard("RequestClipboard", &(session_path(n), &none))
                .await
        }

        async fn set_selection(&self, n: u32, mimes: &[&str]) -> zbus::Result<zbus::Message> {
            let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
            options.insert("mime_types", Variant::from(mimes.to_vec()));
            self.clipboard("SetSelection", &(session_path(n), &options))
                .await
        }

        /// SelectDevices, RequestClipboard when `ask`, and Start for `app_id` as session `n`;
        /// Start's code and whether it enabled the clipboard.
        async fn start_asking(&self, n: u32, app_id: &str, ask: bool) -> (u32, bool) {
            let (handle, path) = self.select(n, app_id, None).await;
            if ask {
                self.request_clipboard(n).await.unwrap();
            }
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let (code, results): (u32, HashMap<String, OwnedVariant>) = self
                .call("Start", &(&handle, &path, app_id, "", &none))
                .await;
            let enabled = results.get("clipboard_enabled");
            (code, enabled.is_some_and(|v| bool::try_from(v).unwrap()))
        }

        /// The data control requests heard, once one with `opcode` came on an object other than
        /// the manager, or after 5 s.
        async fn clipboard_heard(&self, opcode: u32, n: usize) -> Vec<(u32, u32, Vec<u8>)> {
            for _ in 0..500 {
                let heard = self.clipboard_heard.lock().unwrap().clone();
                if heard.iter().filter(|(_, o, _)| *o == opcode).count() >= n {
                    return heard;
                }
                async_io::Timer::after(Duration::from_millis(10)).await;
            }
            self.clipboard_heard.lock().unwrap().clone()
        }

        /// Have the compositor tell the first data control device that the clipboard holds
        /// `offer`, a new copy offering `mimes`. Server object ids count up from 0xff000000.
        fn copied(&self, offer: u32, mimes: &[&str]) {
            let heard = self.clipboard_heard.lock().unwrap().clone();
            let (_, opcode, body) = heard.first().expect("a data control request");
            assert_eq!(*opcode, 1, "get_data_device comes first");
            let device = u32::from_ne_bytes(body[..4].try_into().unwrap());
            let mut sock = self.compositor.lock().unwrap();
            send(&mut sock, device, 0, &offer.to_ne_bytes());
            for m in mimes {
                let mut body = Vec::new();
                put_string(&mut body, m);
                send(&mut sock, offer, 0, &body);
            }
            send(&mut sock, device, 1, &offer.to_ne_bytes());
        }
    }

    /// The next SelectionOwnerChanged on `stream`: its session, types and whether the session
    /// owns the copy.
    async fn owner_changed(stream: &mut zbus::MessageStream) -> (String, Vec<String>, bool) {
        use futures_lite::StreamExt;
        let next = futures_lite::future::or(async { stream.next().await }, async {
            async_io::Timer::after(Duration::from_secs(5)).await;
            None
        });
        let msg = next.await.expect("a SelectionOwnerChanged").unwrap();
        let (session, options): (zbus::OwnedObjectPath, HashMap<String, OwnedVariant>) =
            msg.body().deserialize().unwrap();
        let mimes = Vec::<String>::try_from(options["mime_types"].try_clone().unwrap()).unwrap();
        let own = bool::try_from(&options["session_is_owner"]).unwrap();
        (session.to_string(), mimes, own)
    }

    #[test]
    fn only_a_started_session_granted_the_clipboard_reaches_it_until_it_closes() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, allowed_sharing, &[]).await;
            let (handle, path) = desk.select(1, SHARING, None).await;
            desk.request_clipboard(1).await.unwrap();
            assert!(
                desk.set_selection(1, &["text/plain"]).await.is_err(),
                "no clipboard before Start"
            );
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let (code, results): (u32, HashMap<String, OwnedVariant>) = desk
                .call("Start", &(&handle, &path, SHARING, "", &none))
                .await;
            assert_eq!(code, RESPONSE_OK);
            assert_eq!(
                results
                    .get("clipboard_enabled")
                    .map(|v| bool::try_from(v).unwrap()),
                Some(true)
            );
            assert!(desk.set_selection(1, &["text/plain"]).await.is_ok());
            assert!(
                desk.request_clipboard(1).await.is_err(),
                "the clipboard is asked for before Start"
            );
            desk.close(1).await;
            assert!(
                desk.set_selection(1, &["text/plain"]).await.is_err(),
                "no clipboard once closed"
            );

            assert_eq!(
                desk.start_asking(2, APP, true).await,
                (RESPONSE_OK, false),
                "the box left unticked grants no clipboard"
            );
            assert!(desk.set_selection(2, &["text/plain"]).await.is_err());
            assert_eq!(
                desk.start_asking(3, SHARING, false).await,
                (RESPONSE_OK, false),
                "a session that never asked gets no clipboard"
            );
            assert!(desk.set_selection(3, &["text/plain"]).await.is_err());
            let offered: Vec<_> = (CLIPBOARD_OFFERED.lock().unwrap().iter())
                .filter(|(app, _)| app != SHARING_TOO)
                .cloned()
                .collect();
            assert_eq!(
                offered,
                [
                    (SHARING.to_string(), true),
                    (APP.to_string(), true),
                    (SHARING.to_string(), false)
                ],
                "the box offers the clipboard only to a session that asked for it"
            );
        });
    }

    #[test]
    fn the_session_hears_each_copy_and_reads_only_what_it_was_shown() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            return;
        };
        zbus::block_on(async {
            let desk = Desk::on(bus, allowed_sharing, &[]).await;
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .interface("org.freedesktop.impl.portal.Clipboard")
                .member("SelectionOwnerChanged")
                .build()
                .unwrap();
            let mut stream = zbus::MessageStream::for_match_rule(rule, &desk.client, None)
                .await
                .unwrap();
            assert_eq!(
                desk.start_asking(1, SHARING_TOO, true).await,
                (RESPONSE_OK, true)
            );
            desk.clipboard_heard(1, 1).await;
            let me = session_path(1).to_string();

            desk.copied(
                0xff00_0000,
                &["text/plain", "application/x-reprise-sandboxed"],
            );
            assert_eq!(
                owner_changed(&mut stream).await,
                (me.clone(), vec!["text/plain".to_string()], false),
                "Reprise's marks are not shown"
            );
            let read = |mime: &'static str| {
                let path = session_path(1);
                let desk = &desk;
                async move { desk.clipboard("SelectionRead", &(path, mime)).await }
            };
            assert!(read("text/plain").await.is_ok());
            assert!(read("image/png").await.is_err(), "a type not offered");
            let denied = |r: zbus::Result<zbus::Message>| match r {
                Err(zbus::Error::FDO(e)) => matches!(*e, zbus::fdo::Error::AccessDenied(_)),
                _ => false,
            };
            desk.lock.set_desktop_locked(true);
            assert!(denied(read("text/plain").await), "no read while locked");
            assert!(
                denied(desk.set_selection(1, &["text/plain"]).await),
                "no copy while locked"
            );
            desk.lock.set_desktop_locked(false);
            assert!(read("text/plain").await.is_ok(), "a read once unlocked");

            desk.copied(0xff00_0001, &["text/plain", "x-kde-passwordManagerHint"]);
            assert_eq!(
                owner_changed(&mut stream).await,
                (me.clone(), Vec::new(), false),
                "a password manager's copy shows no types"
            );
            assert!(read("text/plain").await.is_err());

            desk.set_selection(
                1,
                &[
                    "text/plain",
                    "text/uri-list",
                    "application/x-reprise-staged",
                ],
            )
            .await
            .unwrap();
            let heard = desk.clipboard_heard(0, 3).await;
            let offered: Vec<String> = (heard.iter())
                .filter(|(o, op, body)| *op == 0 && body.len() > 4 && *o != heard[0].0)
                .filter_map(|(_, _, body)| {
                    let len = u32::from_ne_bytes(body[..4].try_into().unwrap()) as usize;
                    String::from_utf8(body[4..4 + len - 1].to_vec()).ok()
                })
                .collect();
            assert_eq!(
                offered,
                ["text/plain"],
                "the session's copy offers no file list or mark"
            );
            desk.copied(0xff00_0002, &["text/plain;charset=utf-8", "text/plain"]);
            assert_eq!(
                owner_changed(&mut stream).await,
                (
                    me.clone(),
                    vec![
                        "text/plain;charset=utf-8".to_string(),
                        "text/plain".to_string()
                    ],
                    false
                ),
                "a copy the compositor took before the session's is another program's"
            );
            desk.copied(0xff00_0003, &["text/plain"]);
            assert_eq!(
                owner_changed(&mut stream).await,
                (me, vec!["text/plain".to_string()], true),
                "the session's own copy comes back as its own"
            );
            assert!(
                read("text/plain").await.is_err(),
                "nothing to read of its own copy"
            );
        });
    }
}
