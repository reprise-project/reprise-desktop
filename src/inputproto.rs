//! `reprise_input_v1`, the private global reprise-portal binds. Glue only: each request calls the
//! module that does the work.
//!
//! Protocol objects carry ids: one whose object the compositor already dropped finds nothing.

use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use smithay::reexports::wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, WEnum, backend::ClientId,
};
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use crate::capture::Sharer;
use crate::compositor::{ClientState, State};
use crate::eis::EisId;
use crate::inputcapture::{Added, Barrier, CaptureId};
use crate::remotekeys::KeysId;

use proto::reprise_active_window_v1::RepriseActiveWindowV1;
use proto::reprise_area_pick_v1::{self, RepriseAreaPickV1};
use proto::reprise_color_pick_v1::{self, RepriseColorPickV1};
use proto::reprise_eis_client_v1::{self, RepriseEisClientV1};
use proto::reprise_input_capture_v1::{self, RepriseInputCaptureV1};
use proto::reprise_input_v1::{self, RepriseInputV1};
use proto::reprise_keys_v1::{self, RepriseKeysV1};
use proto::reprise_lock_screen_v1::{self, RepriseLockScreenV1};
use proto::reprise_prompt_v1::ReprisePromptV1;
use proto::reprise_sandboxed_v1::RepriseSandboxedV1;
use proto::reprise_shortcuts_v1::RepriseShortcutsV1;
use proto::reprise_x11_export_v1::RepriseX11ExportV1;

crate::protocol::server_protocol!(
    "protocols/reprise-input-v1.xml",
    wayland_protocols::ext::foreign_toplevel_list::v1::server,
    wayland_protocols::ext::image_capture_source::v1::server
);

const VERSION: u32 = 20;
const APP_STOPPED_SINCE: u32 = 17;
const RECORDER_WINDOW_SINCE: u32 = 20;

pub const DEVICE_KEYBOARD: u32 = 1;
pub const DEVICE_POINTER: u32 = 2;

pub struct InputProto {
    pub eis: crate::eis::EisState,
    pub capture: crate::inputcapture::CaptureState,
    pub shortcuts: crate::globalshortcuts::ShortcutsState,
    pub keys: crate::remotekeys::KeysState,
    pub source: InputSource,
    /// None for input of no app's session, or where the session is not known.
    pub session: Option<AppSession>,
    prompts: Vec<ReprisePromptV1>,
    /// Buttons whose press a consent prompt refused (`State::consent_refuses_button`).
    pub consent_held: Vec<(InputSource, u32)>,
    /// Of version 11 or later, which hear `recorder_granted`.
    pub inputs: Vec<RepriseInputV1>,
    /// Apps stopped while no portal heard it, told to the next one as it binds.
    unheard_stops: BTreeSet<String>,
    /// A recorder started while no portal ran, granted to the next one that binds if it runs then.
    unheard_recorder: Option<RecorderGrant>,
}

/// A recording the user asked for, which the portal starts without a dialog.
#[derive(Clone, Debug)]
pub struct RecorderGrant {
    pub pid: u32,
    /// The toplevel identifier of the one window it records; None for the screens.
    pub window: Option<String>,
}

impl RecorderGrant {
    /// The portal's connections of an older version, bound for one request, hear of no window.
    fn tell(&self, input: &RepriseInputV1) {
        match &self.window {
            None => input.recorder_granted(self.pid),
            Some(id) if input.version() >= RECORDER_WINDOW_SINCE => {
                input.recorder_granted_window(self.pid, id.clone())
            }
            Some(_) => {}
        }
    }
}

/// In lock mode the computer's own input goes to the console's lock (`console::physical`); the rest
/// follows the desktop side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputSource {
    /// The backend's devices.
    Physical,
    /// Reprise's own remote desktop server: the portal's `remote_session` sender, which it makes
    /// only for a session `reprise-rdp` started (`crates/portal/src/trusted.rs`).
    Remote,
    /// An app's RemoteDesktop session. It reaches only the consent prompts the person let it answer
    /// (`crate::consent`).
    App,
    /// Virtual keyboards, virtual pointers and the compositor's own moves.
    #[default]
    Other,
}

impl InputSource {
    /// Whether the person made it, here or over Remote Desktop, and no program.
    pub fn is_person(self) -> bool {
        matches!(self, InputSource::Physical | InputSource::Remote)
    }
}

/// Looked up as it is used, so a session that ended has no name and no rights.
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
            unheard_recorder: None,
        }
    }

    pub fn captured(&self) -> bool {
        self.capture.active.is_some()
    }

    /// "" for an unnamed app, and for input of no app's session.
    pub fn controlling_app(&self) -> &str {
        match self.session {
            Some(AppSession::Eis(id)) => self.eis.get(id).map(|c| c.app.as_str()),
            Some(AppSession::Keys(id)) => self.keys.app_of(id),
            None => None,
        }
        .unwrap_or_default()
    }

    /// None unless the session has a named app and may answer permission prompts.
    pub fn answering_app(&self) -> Option<&str> {
        let may = match self.session? {
            AppSession::Eis(id) => self.eis.get(id)?.answers_prompts,
            AppSession::Keys(id) => self.keys.answers_prompts(id),
        };
        Some(self.controlling_app()).filter(|app| may && !app.is_empty())
    }

    /// The app that asks in the permission prompt of process `pid`. None for a prompt only the
    /// person answers: remote control, input capture, one with no app, not described or described
    /// twice.
    pub fn permission_asker(&self, pid: i32) -> Option<&str> {
        let mut of_pid = (self.prompts.iter())
            .filter_map(|r| r.data::<PromptData>())
            .filter(|d| i32::try_from(d.pid) == Ok(pid));
        let prompt = of_pid.next().filter(|_| of_pid.next().is_none())?;
        (prompt.permission && !prompt.app.is_empty()).then_some(prompt.app.as_str())
    }

    /// The input being handled goes to the capture's receiver, not to this desktop. RemoteDesktop
    /// input never does: a machine in a Deskflow chain is both a client and a server.
    pub fn gated(&self) -> bool {
        self.captured() && !self.of_a_remote_session()
    }

    pub(crate) fn of_a_remote_session(&self) -> bool {
        matches!(self.source, InputSource::Remote | InputSource::App)
    }
}

impl State {
    /// The side the input lands on (the remote one in lock mode) is locked. Releases of what it
    /// holds still go.
    pub fn app_input_locked(&self) -> bool {
        self.desktop_locked() || crate::sessionlock::holds_input(self)
    }

    pub fn grant_recorder(&mut self, grant: RecorderGrant) {
        let inputs = &mut self.inputproto.inputs;
        inputs.retain(|i| i.is_alive());
        for i in inputs.iter() {
            grant.tell(i);
        }
        self.inputproto.unheard_recorder = inputs.is_empty().then_some(grant);
    }

    /// The user stopped sharing with app `app_id`; the portal lets it go on with none of its
    /// shares.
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

    pub fn with_source<R>(&mut self, source: InputSource, f: impl FnOnce(&mut State) -> R) -> R {
        self.with_session(source, None, f)
    }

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

pub use reprisefs::multicall::{is_installed_exe, runs_installed};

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
        if r.version() >= RECORDER_WINDOW_SINCE {
            let recorder = state.recording.as_ref().and_then(|r| r.pid);
            if let Some(g) = proto.unheard_recorder.take().filter(|g| recorder == Some(g.pid)) {
                g.tell(&r);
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

/// `sharer` as in [`ClientState::serves`]; a client's first word stands.
fn captures_serve(client: &Client, sharer: Option<Sharer>) {
    if let Some(d) = client.get_data::<ClientState>() {
        let _ = d.serves.set(sharer);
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
            Request::ConnectEis { id, fd, kind, capture, devices } => {
                let (kind, present) = match kind {
                    WEnum::Value(Kind::RemoteSession) => (crate::eis::Kind::Sender, true),
                    WEnum::Value(Kind::Receiver) => (crate::eis::Kind::Receiver, false),
                    _ => {
                        resource.post_error(Error::InvalidKind, "kind");
                        return;
                    }
                };
                let ask = EisAsk { kind, present, devices, app: String::new() };
                connect_eis(state, resource, data_init, id, fd, capture, ask);
            }
            Request::ConnectAppSender { id, fd, devices, app_id } => {
                let ask =
                    EisAsk { kind: crate::eis::Kind::Sender, present: false, devices, app: app_id };
                connect_eis(state, resource, data_init, id, fd, None, ask);
            }
            Request::CreateCapture { id } => {
                let held = state.inputproto.capture.count_for_client(resource);
                if held >= reprisebus::inputlimits::CAPTURES {
                    resource.post_error(Error::TooMany, "too many captures");
                    return;
                }
                let cid = state.inputproto.capture.next_id();
                let r = data_init.init(id, CaptureData(cid));
                state.inputproto.capture.create(cid, r);
            }
            Request::CreateShortcuts { id, app_id } => {
                let held = state.inputproto.shortcuts.count_for_client(resource);
                if held >= reprisebus::inputlimits::SHORTCUTS {
                    resource.post_error(Error::TooMany, "too many shortcut objects");
                    return;
                }
                let r = data_init.init(id, ShortcutsData);
                state.inputproto.shortcuts.create(r, app_id);
            }
            Request::CreateKeys { id } => {
                let kid = state.keys_create(None);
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
            Request::RemoteCapture => captures_serve(client, Some(Sharer::RemoteDesktop)),
            Request::RecorderCapture => captures_serve(client, None),
            Request::AppCapture { app_id } => captures_serve(client, Some(Sharer::App(app_id))),
            Request::LockScreen { id } => {
                let r = data_init.init(id, LockScreenData::default());
                if let Some(reason) = crate::console::refusal(state) {
                    log::info!("lock mode: refused with {reason:?}");
                    send_ended(&r, reason);
                }
            }
            Request::DescribePrompt { id, pid, kind, app_id } => {
                let data = PromptData {
                    pid,
                    permission: kind == WEnum::Value(PromptKind::Permission),
                    app: app_id,
                };
                let r = data_init.init(id, data);
                state.inputproto.prompts.push(r);
            }
            Request::CreateFramedSource { source, toplevel_handle } => {
                crate::capture::framed_source(state, source, &toplevel_handle, data_init)
            }
            Request::Destroy => {}
        }
    }
}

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
    let EisAsk { kind, present, devices, app } = ask;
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
                // Disconnecting the old receiver releases the capture if active.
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
            // The portal still owns the object and destroys it when it gives up.
            data_init.init(id, EisClientData(None));
        }
    }
}

#[derive(Default)]
pub struct LockScreenData {
    ended: AtomicBool,
}

/// Later requests of `r` do nothing.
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
            c.answers_prompts = allow == 1;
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
            Request::Release { activation_id, has_position, x, y } => {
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

pub struct ShortcutsData;

crate::protocol::no_requests!(ShortcutsData, RepriseShortcutsV1, |_, state, resource| {
    state.inputproto.shortcuts.destroy(resource);
});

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

#[derive(Default)]
pub struct PickData {
    asker: OnceLock<String>,
}

impl PickData {
    pub fn asker_of(r: &impl Resource) -> Option<&str> {
        let app = r.data::<PickData>()?.asker.get()?;
        Some(app.as_str()).filter(|a| !a.is_empty())
    }
}

impl Dispatch2<RepriseColorPickV1, State> for PickData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &RepriseColorPickV1,
        request: reprise_color_pick_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let reprise_color_pick_v1::Request::Asker { app_id } = request
            && self.asker.set(app_id).is_ok()
        {
            state.color_pick_asker(resource);
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &RepriseColorPickV1) {
        state.color_pick_gone(resource);
    }
}

impl Dispatch2<RepriseAreaPickV1, State> for PickData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &RepriseAreaPickV1,
        request: reprise_area_pick_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let reprise_area_pick_v1::Request::Asker { app_id } = request
            && self.asker.set(app_id).is_ok()
        {
            state.area_pick_asker(resource);
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &RepriseAreaPickV1) {
        state.area_pick_gone(resource);
    }
}

pub struct PromptData {
    pid: u32,
    permission: bool,
    app: String,
}

crate::protocol::no_requests!(PromptData, ReprisePromptV1, |_, state, resource| {
    state.inputproto.prompts.retain(|p| p != resource);
});

pub struct ActiveWindowData;

crate::protocol::no_requests!(ActiveWindowData, RepriseActiveWindowV1);

/// An export_x11_window answer: the handle it gave, if any, until the portal destroys it.
pub struct X11ExportData(Option<String>);

crate::protocol::no_requests!(X11ExportData, RepriseX11ExportV1, |data, state, _| {
    if let Some(handle) = &data.0 {
        state.unexport_foreign(handle);
    }
});

pub struct SandboxedData;

crate::protocol::no_requests!(SandboxedData, RepriseSandboxedV1, |_, state, resource| {
    state.toplevels.sandbox_watchers.retain(|w| w != resource);
});
