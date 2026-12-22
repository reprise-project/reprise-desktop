//! `reprise_input_v1`, the private global reprise-portal binds. Glue only: each request calls
//! `eis`, `inputcapture`, `globalshortcuts`, `remotekeys`, `toplevels`, `colorpickview`, `regionview`, `screenshot`, `xdgforeign` or `console`.
//!
//! Protocol objects carry ids, not the objects themselves: a resource whose
//! object the compositor already dropped finds nothing behind its id.

use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use smithay::reexports::wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, WEnum, backend::ClientId,
};
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use crate::compositor::State;
use crate::eis::EisId;
use crate::globalshortcuts::ShortcutsId;
use crate::inputcapture::{Added, Barrier, CaptureId};
use crate::remotekeys::KeysId;

use proto::reprise_active_window_v1::{self, RepriseActiveWindowV1};
use proto::reprise_area_pick_v1::{self, RepriseAreaPickV1};
use proto::reprise_color_pick_v1::{self, RepriseColorPickV1};
use proto::reprise_eis_client_v1::{self, RepriseEisClientV1};
use proto::reprise_input_capture_v1::{self, RepriseInputCaptureV1};
use proto::reprise_input_v1::{self, RepriseInputV1};
use proto::reprise_keys_v1::{self, RepriseKeysV1};
use proto::reprise_lock_screen_v1::{self, RepriseLockScreenV1};
use proto::reprise_prompt_v1::{self, ReprisePromptV1};
use proto::reprise_sandboxed_v1::{self, RepriseSandboxedV1};
use proto::reprise_shortcuts_v1::{self, RepriseShortcutsV1};
use proto::reprise_x11_export_v1::{self, RepriseX11ExportV1};

#[allow(
    dead_code,
    non_camel_case_types,
    non_upper_case_globals,
    unused_imports,
    clippy::all
)]
pub mod proto {
    // The scanner macros open the XML with File::open, which leaves cargo no
    // dependency edge; this keeps an edit to the protocol rebuilding us.
    const _: &[u8] = include_bytes!("../protocols/reprise-input-v1.xml");

    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/reprise-input-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("protocols/reprise-input-v1.xml");
}

const VERSION: u32 = 18;
const APP_STOPPED_SINCE: u32 = 17;

pub const DEVICE_KEYBOARD: u32 = 1;
pub const DEVICE_POINTER: u32 = 2;

pub struct InputProto {
    pub eis: crate::eis::EisState,
    pub capture: crate::inputcapture::CaptureState,
    pub shortcuts: crate::globalshortcuts::ShortcutsState,
    pub keys: crate::remotekeys::KeysState,
    /// Where the input being handled comes from.
    pub source: InputSource,
    /// The app's session the input being handled is from; None for input of any other source, and
    /// where the session is not known.
    pub session: Option<AppSession>,
    /// The portal's prompts, as `describe_prompt` told them.
    prompts: Vec<ReprisePromptV1>,
    /// Buttons whose press a consent prompt refused (`State::consent_refuses_button`).
    pub consent_held: Vec<u32>,
    /// The portal's `reprise_input_v1` objects of version 11 or later, which hear
    /// `recorder_granted` and `app_stopped`.
    pub inputs: Vec<RepriseInputV1>,
    /// Apps stopped while no portal heard it, told to the next one as it binds.
    unheard_stops: BTreeSet<String>,
}

/// Where the input being handled comes from. In lock mode the computer's own goes to the
/// console's lock (`console::physical`); the rest follows the desktop side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputSource {
    /// The backend's devices.
    Physical,
    /// Reprise's own remote desktop server: the portal's `remote_session` sender, which it makes
    /// only for a session `reprise-rdp` started (`crates/portal/src/trusted.rs`).
    Remote,
    /// An app's RemoteDesktop session: a plain sender or a keys object. It drives the desktop
    /// as `Remote` does, but reaches only the consent prompts the person let it answer
    /// (`crate::consent`).
    App,
    /// Virtual keyboards, virtual pointers and the compositor's own moves.
    #[default]
    Other,
}

/// An app's RemoteDesktop session, by the object its input comes through. What the portal said of
/// it is looked up as it is used, so a session that ended has no name and no rights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppSession {
    Eis(EisId),
    Keys(KeysId),
}

impl InputProto {
    pub fn new(dh: &DisplayHandle) -> InputProto {
        dh.create_global::<State, RepriseInputV1, _>(VERSION, InputGlobal);
        InputProto {
            eis: Default::default(),
            capture: Default::default(),
            shortcuts: Default::default(),
            keys: Default::default(),
            source: InputSource::Other,
            session: None,
            prompts: Vec::new(),
            consent_held: Vec::new(),
            inputs: Vec::new(),
            unheard_stops: BTreeSet::new(),
        }
    }

    pub fn captured(&self) -> bool {
        self.capture.active.is_some()
    }

    /// The app id of the app's session the input being handled is from, "" for an unnamed app.
    pub fn controlling_app(&self) -> &str {
        match self.session {
            Some(AppSession::Eis(id)) => self.eis.get(id).map(|c| c.app()),
            Some(AppSession::Keys(id)) => self.keys.app_of(id),
            None => None,
        }
        .unwrap_or_default()
    }

    /// The app id of the session the input being handled is from, when that session may answer
    /// permission prompts.
    pub fn answering_app(&self) -> Option<&str> {
        let may = match self.session? {
            AppSession::Eis(id) => self.eis.get(id)?.answers_prompts(),
            AppSession::Keys(id) => self.keys.answers_prompts(id),
        };
        Some(self.controlling_app()).filter(|app| may && !app.is_empty())
    }

    /// The app that asks in the permission prompt of process `pid`, which a session that may
    /// answer prompts reaches unless it is that app's. None for a prompt only the person
    /// answers: a remote control or input capture one, one the portal did not describe or gave no
    /// app for, and one with two descriptions.
    pub fn permission_asker(&self, pid: i32) -> Option<&str> {
        let mut of_pid = (self.prompts.iter())
            .filter_map(|r| r.data::<PromptData>())
            .filter(|d| i32::try_from(d.pid) == Ok(pid));
        let prompt = of_pid.next().filter(|_| of_pid.next().is_none())?;
        (prompt.permission && !prompt.app.is_empty()).then_some(prompt.app.as_str())
    }

    /// Whether the input being handled goes to the capture's receiver instead of
    /// this desktop. A RemoteDesktop sender's injected input drives this desktop
    /// even while a capture holds the physical devices (a machine in a Deskflow
    /// chain is both a client and a server).
    pub fn gated(&self) -> bool {
        self.captured() && !matches!(self.source, InputSource::Remote | InputSource::App)
    }
}

impl State {
    /// Whether an app's RemoteDesktop input is held back because the side it lands on (the remote
    /// one in lock mode) is locked; only releases of what it holds still go.
    pub fn app_input_locked(&self) -> bool {
        self.desktop_locked() || crate::sessionlock::holds_input(self)
    }

    /// Tell the portal that recorder `pid` serves a recording the user asked for, so its
    /// ScreenCast session starts without a dialog.
    pub fn grant_recorder(&mut self, pid: u32) {
        let inputs = &mut self.inputproto.inputs;
        inputs.retain(|i| i.is_alive());
        if inputs.is_empty() {
            log::warn!("no portal heard the recorder's grant; it asks to share the screen");
        }
        for i in inputs.iter() {
            i.recorder_granted(pid);
        }
    }

    /// Tell the portal that the user stopped sharing with app `app_id`, so it lets the app go on
    /// with none of its shares.
    pub fn app_share_stopped(&mut self, app_id: &str) {
        let inputs = &mut self.inputproto.inputs;
        inputs.retain(|i| i.is_alive());
        let mut heard = false;
        for i in inputs.iter().filter(|i| i.version() >= APP_STOPPED_SINCE) {
            i.app_stopped(app_id.to_string());
            heard = true;
        }
        if !heard {
            (self.inputproto.unheard_stops).insert(app_id.to_string());
        }
    }

    /// Run `f` with `source` as the input being handled, then put the last one back.
    pub fn with_source<R>(&mut self, source: InputSource, f: impl FnOnce(&mut State) -> R) -> R {
        self.with_session(source, None, f)
    }

    /// [`State::with_source`] for the input of `session`, an app's.
    pub fn with_session<R>(
        &mut self,
        source: InputSource,
        session: Option<AppSession>,
        f: impl FnOnce(&mut State) -> R,
    ) -> R {
        let was = std::mem::replace(&mut self.inputproto.source, source);
        let last = std::mem::replace(&mut self.inputproto.session, session);
        let outer = crate::wake::input_starts(self);
        let r = f(self);
        crate::wake::input_ends(self, outer);
        self.inputproto.source = was;
        self.inputproto.session = last;
        r
    }
}

/// Where installed Reprise programs live; both are root-owned, so a match
/// means root put the binary there.
const INSTALL_DIRS: &[&str] = &["/usr/bin/", "/usr/local/bin/"];

/// Whether `exe`, a `/proc/<pid>/exe` target, is `program` in `INSTALL_DIRS`.
/// The kernel appends " (deleted)" once an upgrade replaces the file.
pub fn is_installed_exe(exe: &[u8], program: &str) -> bool {
    let exe = exe.strip_suffix(b" (deleted)").unwrap_or(exe);
    INSTALL_DIRS.iter().any(|d| {
        exe.strip_prefix(d.as_bytes())
            .is_some_and(|name| name == program.as_bytes())
    })
}

/// Whether process `pid` runs the installed `program`: its own binary, or the installed
/// multi-call binary started as `program`.
pub fn runs_installed(pid: i32, program: &str) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else {
        return false;
    };
    let exe = exe.as_os_str().as_bytes();
    is_installed_exe(exe, program)
        || (is_installed_exe(exe, reprisefs::multicall::BINARY)
            && reprisefs::multicall::program_of(pid) == Some(program))
}

pub struct InputGlobal;

pub struct InputData;

impl GlobalDispatch2<RepriseInputV1, State> for InputGlobal {
    fn bind(
        &self,
        state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<RepriseInputV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        let r = data_init.init(resource, InputData);
        let proto = &mut state.inputproto;
        proto.inputs.retain(|i| i.is_alive());
        if r.version() >= APP_STOPPED_SINCE {
            for app_id in std::mem::take(&mut proto.unheard_stops) {
                r.app_stopped(app_id);
            }
        }
        if r.version() >= 11 {
            proto.inputs.push(r);
        }
    }

    fn can_view(&self, client: &Client) -> bool {
        crate::sandbox::client_may_see(client, "reprise_input_v1")
    }
}

impl Dispatch2<RepriseInputV1, State> for InputData {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        resource: &RepriseInputV1,
        request: reprise_input_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        use reprise_input_v1::{Error, Kind, PromptKind, Request};
        match request {
            Request::ConnectEis {
                id,
                fd,
                kind,
                capture,
                devices,
            } => {
                let (kind, present) = match kind {
                    WEnum::Value(Kind::Sender) => (crate::eis::Kind::Sender, false),
                    WEnum::Value(Kind::RemoteSession) => (crate::eis::Kind::Sender, true),
                    WEnum::Value(Kind::Receiver) => (crate::eis::Kind::Receiver, false),
                    _ => {
                        resource.post_error(Error::InvalidKind, "kind");
                        return;
                    }
                };
                let ask = EisAsk {
                    kind,
                    present,
                    devices,
                    app: String::new(),
                };
                connect_eis(state, resource, data_init, id, fd, capture, ask);
            }
            Request::ConnectAppSender {
                id,
                fd,
                devices,
                app_id,
            } => {
                let ask = EisAsk {
                    kind: crate::eis::Kind::Sender,
                    present: false,
                    devices,
                    app: app_id,
                };
                connect_eis(state, resource, data_init, id, fd, None, ask);
            }
            Request::CreateCapture { id } => {
                let held = state.inputproto.capture.count_for_client(resource);
                if held >= crate::inputcapture::MAX_CAPTURES_PER_CLIENT {
                    resource.post_error(Error::TooMany, "too many captures");
                    return;
                }
                let cid = state.inputproto.capture.next_id();
                let r = data_init.init(id, CaptureData(cid));
                state.inputproto.capture.create(cid, r);
            }
            Request::CreateShortcuts { id, app_id } => {
                let held = state.inputproto.shortcuts.count_for_client(resource);
                if held >= crate::globalshortcuts::MAX_PER_CLIENT {
                    resource.post_error(Error::TooMany, "too many shortcut objects");
                    return;
                }
                let sid = state.inputproto.shortcuts.next_id();
                let r = data_init.init(id, ShortcutsData(sid));
                state.inputproto.shortcuts.create(sid, r, app_id);
            }
            Request::CreateKeys { id } => {
                // From version 10 an app's keys come through create_app_keys.
                let app = (resource.version() < 10).then(String::new);
                let kid = state.keys_create(app);
                data_init.init(id, KeysData(kid));
            }
            Request::CreateAppKeys { id, app_id } => {
                let kid = state.keys_create(Some(app_id));
                data_init.init(id, KeysData(kid));
            }
            Request::WatchSandboxed { id } => {
                let r = data_init.init(id, SandboxedData);
                state.watch_sandboxed(r);
            }
            Request::PickColor { id } => {
                let r = data_init.init(id, PickData::default());
                state.open_color_pick(crate::colorpickview::Asker::Portal(r));
            }
            Request::PickArea { id, app } => {
                let r = data_init.init(id, PickData::default());
                state.pick_area(r, app);
            }
            Request::ActiveWindow { id } => {
                let r = data_init.init(id, ActiveWindowData);
                r.window(state.active_window_identifier().unwrap_or_default());
            }
            Request::ExportX11Window { id, window, pid } => {
                let handle = state.export_x11(window, pid);
                let r = data_init.init(id, X11ExportData(handle.clone()));
                r.handle(handle.unwrap_or_default());
            }
            Request::RemoteCapture => {
                if let Some(d) = client.get_data::<crate::compositor::ClientState>() {
                    d.remote_capture.store(true, Ordering::Relaxed);
                }
            }
            Request::RecorderCapture => {
                if let Some(d) = client.get_data::<crate::compositor::ClientState>() {
                    d.recorder_capture.store(true, Ordering::Relaxed);
                }
            }
            Request::AppCapture { app_id } => {
                if let Some(d) = client.get_data::<crate::compositor::ClientState>() {
                    let _ = d.capture_app.set(app_id);
                }
            }
            Request::LockScreen { id } => {
                let r = data_init.init(id, LockScreenData::default());
                if let Some(reason) = crate::console::refusal(state) {
                    log::info!("lock mode: refused with {reason:?}");
                    send_ended(&r, reason);
                }
            }
            Request::DescribePrompt {
                id,
                pid,
                kind,
                app_id,
            } => {
                let data = PromptData {
                    pid,
                    permission: kind == WEnum::Value(PromptKind::Permission),
                    app: app_id,
                };
                let r = data_init.init(id, data);
                state.inputproto.prompts.push(r);
            }
            Request::Destroy => {}
        }
    }
}

/// What a connect_eis or connect_app_sender asks for, besides its object, fd and capture.
struct EisAsk {
    kind: crate::eis::Kind,
    present: bool,
    devices: u32,
    app: String,
}

fn connect_eis(
    state: &mut State,
    resource: &RepriseInputV1,
    data_init: &mut DataInit<'_, State>,
    id: New<RepriseEisClientV1>,
    fd: std::os::fd::OwnedFd,
    capture: Option<RepriseInputCaptureV1>,
    ask: EisAsk,
) {
    use reprise_input_v1::Error;
    let EisAsk {
        kind,
        present,
        devices,
        app,
    } = ask;
    let cap = capture
        .as_ref()
        .and_then(|c| c.data::<CaptureData>())
        .map(|d| d.0)
        .filter(|&c| state.inputproto.capture.get(c).is_some());
    if kind == crate::eis::Kind::Receiver && cap.is_none() {
        resource.post_error(Error::CaptureRequired, "receiver needs a capture");
        return;
    }
    if kind == crate::eis::Kind::Sender && cap.is_some() {
        resource.post_error(Error::CaptureForbidden, "sender with a capture");
        return;
    }
    if kind == crate::eis::Kind::Sender && crate::console::asked_in_lock_mode(state, &resource.id())
    {
        log::info!("connect_eis: a sender asked for before lock mode's end refused");
        data_init.init(id, EisClientData(None));
        return;
    }
    match state.eis_connect(fd, kind, present, cap, devices, app) {
        Ok(ec) => {
            if let Some(c) = cap {
                // A capture has one receiver; a second replaces the first, and disconnecting
                // the old one releases the capture if active.
                let old = state.inputproto.capture.get(c).and_then(|c| c.receiver);
                if let Some(old) = old {
                    state.eis_disconnect(old);
                }
                if let Some(c) = state.inputproto.capture.get_mut(c) {
                    c.receiver = Some(ec);
                }
            }
            data_init.init(id, EisClientData(Some(ec)));
        }
        Err(e) => {
            log::warn!("connect_eis: {e}");
            // A live resource with no client behind it: the portal still owns it and
            // destroys it when it gives up.
            data_init.init(id, EisClientData(None));
        }
    }
}

#[derive(Default)]
pub struct LockScreenData {
    /// Set once `ended` went: the object does nothing more.
    ended: AtomicBool,
}

/// Send `r` `ended(reason)`; its later requests do nothing.
pub fn send_ended(r: &RepriseLockScreenV1, reason: reprise_lock_screen_v1::Reason) {
    if let Some(d) = r.data::<LockScreenData>() {
        d.ended.store(true, Ordering::Relaxed);
    }
    r.ended(reason);
}

impl Dispatch2<RepriseLockScreenV1, State> for LockScreenData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &RepriseLockScreenV1,
        request: reprise_lock_screen_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        use reprise_lock_screen_v1::Request;
        if self.ended.load(Ordering::Relaxed) {
            return;
        }
        let monitors = match request {
            Request::SetLayout { monitors } => monitors,
            Request::SetClients { addresses } => {
                match crate::console::parse_clients(&addresses) {
                    Some(clients) => crate::console::set_clients(state, &resource.id(), clients),
                    None => log::warn!("lock mode: {} bytes of addresses ignored", addresses.len()),
                }
                return;
            }
            _ => return,
        };
        let Some(layout) = crate::console::parse_layout(&monitors) else {
            log::warn!("lock mode: a layout of {} bytes ignored", monitors.len());
            return;
        };
        if crate::console::holds(state, &resource.id()) {
            crate::console::relayout(state, layout);
        } else if let Some(reason) = crate::console::refusal(state) {
            log::info!("lock mode: refused with {reason:?}");
            send_ended(resource, reason);
        } else {
            crate::console::begin(state, resource.id(), layout);
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &RepriseLockScreenV1) {
        crate::console::end(state, resource.id());
    }
}

pub struct EisClientData(Option<EisId>);

impl Dispatch2<RepriseEisClientV1, State> for EisClientData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &RepriseEisClientV1,
        request: reprise_eis_client_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let reprise_eis_client_v1::Request::AnswerPrompts { allow } = request
            && let Some(c) = self.0.and_then(|id| state.inputproto.eis.get_mut(id))
        {
            c.answer_prompts(allow == 1);
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, _resource: &RepriseEisClientV1) {
        if let Some(id) = self.0 {
            state.eis_disconnect(id);
        }
    }
}

pub struct CaptureData(CaptureId);

impl Dispatch2<RepriseInputCaptureV1, State> for CaptureData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &RepriseInputCaptureV1,
        request: reprise_input_capture_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        use reprise_input_capture_v1::Request;
        let cap = self.0;
        match request {
            Request::ClearBarriers => state.capture_clear_barriers(cap),
            Request::AddBarrier { id, x1, y1, x2, y2 } => {
                let Some(c) = state.inputproto.capture.get_mut(cap) else {
                    return;
                };
                match crate::inputcapture::add_barrier(
                    &mut c.barriers,
                    Barrier { id, x1, y1, x2, y2 },
                ) {
                    Added::Ok => {}
                    Added::Invalid => {
                        log::info!("input capture: barrier {id} ({x1},{y1})-({x2},{y2}) dropped");
                    }
                    Added::TooMany => {
                        resource.post_error(reprise_input_v1::Error::TooMany, "too many barriers")
                    }
                }
            }
            Request::Enable => {
                if let Some(c) = state.inputproto.capture.get_mut(cap) {
                    c.enabled = true;
                }
            }
            Request::Disable => state.capture_disable(cap),
            Request::Release {
                activation_id,
                has_position,
                x,
                y,
            } => {
                let pos = (has_position != 0).then_some((x, y));
                // 0 is not a real activation id: it means "whatever is active".
                let activation = (activation_id != 0).then_some(activation_id);
                state.capture_release(cap, activation, pos);
            }
            Request::Destroy => {}
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, _resource: &RepriseInputCaptureV1) {
        state.capture_destroy(self.0);
    }
}

pub struct ShortcutsData(ShortcutsId);

impl Dispatch2<RepriseShortcutsV1, State> for ShortcutsData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &RepriseShortcutsV1,
        _request: reprise_shortcuts_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, _resource: &RepriseShortcutsV1) {
        state.inputproto.shortcuts.destroy(self.0);
    }
}

pub struct KeysData(KeysId);

impl Dispatch2<RepriseKeysV1, State> for KeysData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &RepriseKeysV1,
        request: reprise_keys_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        use crate::remotekeys::Pointer;
        use reprise_keys_v1::{Axis, KeyState, Request};
        let down = |s: WEnum<KeyState>| s == WEnum::Value(KeyState::Pressed);
        let pointer = match request {
            Request::Key { key, state: s } => return state.keys_key(self.0, key, down(s)),
            Request::Keysym { keysym, state: s } => {
                return state.keys_keysym(self.0, keysym, down(s));
            }
            Request::AnswerPrompts { allow } => {
                return state.inputproto.keys.answer_prompts(self.0, allow == 1);
            }
            Request::Destroy => return,
            Request::PointerMotion { dx, dy } => Pointer::Motion(dx, dy),
            Request::PointerMotionAbsolute { output, x, y } => {
                Pointer::MotionAbsolute(output, x, y)
            }
            Request::PointerButton { button, state: s } => Pointer::Button(button, down(s)),
            Request::PointerAxis { dx, dy } => Pointer::Axis(dx, dy),
            Request::PointerAxisDiscrete { axis, steps } => match axis {
                WEnum::Value(Axis::Vertical) => Pointer::Wheel(0, steps),
                WEnum::Value(Axis::Horizontal) => Pointer::Wheel(steps, 0),
                _ => return,
            },
        };
        state.keys_pointer(self.0, pointer);
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, _resource: &RepriseKeysV1) {
        state.keys_destroy(self.0);
    }
}

/// What a pick of the portal's knows: the app id `asker` gave, once.
#[derive(Default)]
pub struct PickData {
    asker: OnceLock<String>,
}

impl PickData {
    /// The app that asked for the pick of `r`; None when the portal gave none.
    pub fn asker_of(r: &impl Resource) -> Option<&str> {
        let app = r.data::<PickData>()?.asker.get()?;
        Some(app.as_str()).filter(|a| !a.is_empty())
    }
}

impl Dispatch2<RepriseColorPickV1, State> for PickData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &RepriseColorPickV1,
        request: reprise_color_pick_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let reprise_color_pick_v1::Request::Asker { app_id } = request {
            let _ = self.asker.set(app_id);
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &RepriseColorPickV1) {
        state.color_pick_gone(resource);
    }
}

impl Dispatch2<RepriseAreaPickV1, State> for PickData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &RepriseAreaPickV1,
        request: reprise_area_pick_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let reprise_area_pick_v1::Request::Asker { app_id } = request {
            let _ = self.asker.set(app_id);
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &RepriseAreaPickV1) {
        state.area_pick_gone(resource);
    }
}

/// What `describe_prompt` said of a prompt.
pub struct PromptData {
    pid: u32,
    permission: bool,
    app: String,
}

impl Dispatch2<ReprisePromptV1, State> for PromptData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &ReprisePromptV1,
        _request: reprise_prompt_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ReprisePromptV1) {
        state.inputproto.prompts.retain(|p| p != resource);
    }
}

pub struct ActiveWindowData;

impl Dispatch2<RepriseActiveWindowV1, State> for ActiveWindowData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &RepriseActiveWindowV1,
        _request: reprise_active_window_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }
}

/// An export_x11_window answer: the handle it gave, if any, until the portal destroys it.
pub struct X11ExportData(Option<String>);

impl Dispatch2<RepriseX11ExportV1, State> for X11ExportData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &RepriseX11ExportV1,
        _request: reprise_x11_export_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, _resource: &RepriseX11ExportV1) {
        if let Some(handle) = &self.0 {
            state.unexport_foreign(handle);
        }
    }
}

pub struct SandboxedData;

impl Dispatch2<RepriseSandboxedV1, State> for SandboxedData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &RepriseSandboxedV1,
        _request: reprise_sandboxed_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &RepriseSandboxedV1) {
        state.toplevels.sandbox_watchers.retain(|w| w != resource);
    }
}
