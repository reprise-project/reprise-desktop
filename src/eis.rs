use std::ops::RangeInclusive;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::raw::c_int;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use reis::eis;
use reis::enumflags2::BitFlags;
use reis::request::{Device, DeviceCapability, EisRequest, EisRequestConverter, Seat};
use reprisekit::textedit::EditKey;
use smithay::{
    backend::input::{Axis, AxisSource, ButtonState, InputTime},
    input::{
        keyboard::{Keycode, xkb},
        pointer::AxisFrame,
    },
    reexports::calloop::{
        Interest, Mode, PostAction, RegistrationToken,
        generic::Generic,
        timer::{TimeoutAction, Timer},
    },
    utils::{Logical, Point, Rectangle},
};

use crate::compositor::State;
use crate::inputcapture::CaptureId;
use crate::inputproto::{AppSession, InputSource};
use crate::keyroute::KeyRoute;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sender,
    Receiver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EisId(u64);

pub struct Devices {
    pub pointer: Option<Device>,
    pub pointer_abs: Option<Device>,
    pub keyboard: Option<Device>,
    caps: BitFlags<DeviceCapability>,
}

impl Devices {
    pub fn iter(&self) -> impl Iterator<Item = &Device> {
        [&self.pointer, &self.pointer_abs, &self.keyboard]
            .into_iter()
            .flatten()
    }

    fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }

    /// A set is always removed whole: the next bind would stack a second set on a device left
    /// behind.
    fn remove_all(&self) {
        for d in self.iter() {
            d.remove();
        }
    }
}

enum Phase {
    Handshake(reis::handshake::EisHandshaker),
    Connected(EisRequestConverter),
}

pub struct EisClient {
    id: EisId,
    pub kind: Kind,
    /// A sender with someone at the other end: `reprise_input_v1`'s remote_session.
    present: bool,
    /// The app id the portal named for an app's sender, "" when it named none.
    app: String,
    /// `answer_prompts`: the person let the app's session answer permission prompts.
    answers_prompts: bool,
    allowed: BitFlags<DeviceCapability>,
    pub capture: Option<CaptureId>,
    context: eis::Context,
    relay: Relay,
    phase: Phase,
    seat: Option<Seat>,
    devices: Option<Devices>,
    pressed_keys: Vec<u32>,
    pressed_buttons: Vec<u32>,
    source: RegistrationToken,
    /// Set while the socket is full: `source` is disabled and nothing is read until it drains.
    writer: Option<RegistrationToken>,
    /// Drops the client `STALL_LIMIT` after `writer` was set.
    stall: Option<RegistrationToken>,
    retry: Option<RegistrationToken>,
    /// The last `pump` stopped at `BATCH`, so reis may still hold parsed
    /// requests; the socket stays unread until they are handled.
    backlog: bool,
    /// Input requests reis holds for a frame: taken minus given back. Past `MAX_UNFRAMED` the
    /// client is dropped.
    unframed: usize,
    /// A write failed; the client is let go on the next idle turn.
    closing: bool,
    /// When a bind last changed the devices.
    rebound: Option<Instant>,
    /// Two binds changed the devices within `REBIND_GAP`: the client is not read until `retry`
    /// fires `REBIND_GAP` later.
    paused: bool,
}

impl EisClient {
    pub fn devices(&self) -> Option<&Devices> {
        self.devices.as_ref()
    }

    pub fn app(&self) -> &str {
        &self.app
    }

    pub fn answers_prompts(&self) -> bool {
        self.answers_prompts
    }

    pub fn answer_prompts(&mut self, allow: bool) {
        self.answers_prompts = allow;
    }

    /// Whose input this sender's is: the remote desktop server's when `present`, else an app's.
    fn source(&self) -> InputSource {
        if self.present {
            InputSource::Remote
        } else {
            InputSource::App
        }
    }

    fn write_out(&mut self) -> std::io::Result<bool> {
        loop {
            let reis_done = match self.context.flush() {
                Ok(()) => true,
                Err(rustix::io::Errno::AGAIN) => false,
                Err(e) => return Err(e.into()),
            };
            if !self.relay.forward()? {
                return Ok(false);
            }
            if reis_done {
                return Ok(true);
            }
        }
    }
}

#[derive(Default)]
pub struct EisState {
    clients: Vec<EisClient>,
    next_id: u64,
    /// The seat keymap as a sealed memfd and its size, shared by every keyboard device;
    /// `eis_readvertise` drops it.
    keymap: Option<(OwnedFd, u32)>,
}

impl EisState {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.clients.is_empty()
    }

    #[cfg(test)]
    pub fn clients(&self) -> &[EisClient] {
        &self.clients
    }

    pub fn get(&self, id: EisId) -> Option<&EisClient> {
        self.clients.iter().find(|c| c.id == id)
    }

    pub fn get_mut(&mut self, id: EisId) -> Option<&mut EisClient> {
        self.clients.iter_mut().find(|c| c.id == id)
    }

    /// The app ids of the apps' senders that have a device, "" for an unnamed app.
    pub fn app_senders(&self) -> impl Iterator<Item = &str> {
        (self.clients.iter())
            .filter(|c| c.kind == Kind::Sender && !c.present)
            .filter(|c| c.seat.is_some() && c.devices.is_some())
            .map(|c| c.app.as_str())
    }
}

/// Forwards reis's handshake_version at once: an ei client says nothing until
/// it has it, so no read would ever trigger the forward.
fn open(
    stream: UnixStream,
) -> Result<(Relay, eis::Context, reis::handshake::EisHandshaker), String> {
    let (mut relay, theirs) = Relay::new(stream).map_err(|e| format!("eis relay: {e}"))?;
    let context = eis::Context::new(theirs).map_err(|e| format!("eis context: {e}"))?;
    let handshaker = reis::handshake::EisHandshaker::new(&context, 1);
    relay.forward().map_err(|e| format!("eis handshake: {e}"))?;
    Ok((relay, context, handshaker))
}

/// From Linux 6.16's `asm-generic/socket.h`; libc does not export it yet.
const SO_PASSRIGHTS: c_int = 83;

/// Makes a peer's `sendmsg` with SCM_RIGHTS fail with EPERM: reis keeps every fd a peer sends until
/// the context drops, and no ei request takes one. Fails on a kernel without the option, and the
/// client is refused.
fn refuse_fds(sock: &UnixStream) -> std::io::Result<()> {
    let off: c_int = 0;
    // SAFETY: `sock` is an open socket and `off` a live c_int of the given size.
    let r = unsafe {
        libc::setsockopt(
            sock.as_raw_fd(),
            libc::SOL_SOCKET,
            SO_PASSRIGHTS,
            &off as *const c_int as *const libc::c_void,
            size_of::<c_int>() as libc::socklen_t,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

const READ_CAP: usize = 16 * 1024;

/// reis reads until EAGAIN, so a fast sender would keep one read going without end: it gets one end
/// of a socketpair instead, fed at most `READ_CAP` bytes per `fill`.
struct Relay {
    peer: UnixStream,
    inner: UnixStream,
    out: Vec<u8>,
    /// The fds that go with the first byte of `out`.
    out_fds: Vec<OwnedFd>,
}

impl Relay {
    fn new(peer: UnixStream) -> std::io::Result<(Relay, UnixStream)> {
        let (inner, theirs) = UnixStream::pair()?;
        peer.set_nonblocking(true)?;
        inner.set_nonblocking(true)?;
        let relay = Relay {
            peer,
            inner,
            out: Vec::new(),
            out_fds: Vec::new(),
        };
        Ok((relay, theirs))
    }

    fn fill(&self, context: &eis::Context) -> std::io::Result<usize> {
        use std::io::{ErrorKind, Read, Write};
        let mut buf = [0u8; READ_CAP];
        let n = match (&self.peer).read(&mut buf) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(0),
            Err(e) => return Err(e),
        };
        let mut off = 0;
        while off < n {
            match (&self.inner).write(&buf[off..n]) {
                Ok(k) => off += k,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if context.read()? == 0 {
                        return Err(ErrorKind::WouldBlock.into());
                    }
                }
                Err(e) => return Err(e),
            }
        }
        context.read()?;
        Ok(n)
    }

    fn forward(&mut self) -> std::io::Result<bool> {
        use rustix::io::Errno;
        use rustix::net::{
            RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
            SendAncillaryMessage, SendFlags,
        };
        use std::io::{IoSlice, IoSliceMut};
        use std::mem::MaybeUninit;
        loop {
            if self.out.is_empty() {
                let mut buf = [0u8; 4096];
                let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(32))];
                let mut cmsg = RecvAncillaryBuffer::new(&mut space);
                let got = match rustix::net::recvmsg(
                    &self.inner,
                    &mut [IoSliceMut::new(&mut buf)],
                    &mut cmsg,
                    RecvFlags::CMSG_CLOEXEC | RecvFlags::DONTWAIT,
                ) {
                    Ok(r) => r.bytes,
                    Err(Errno::AGAIN) => return Ok(true),
                    Err(e) => return Err(e.into()),
                };
                if got == 0 {
                    return Ok(true);
                }
                self.out.extend_from_slice(&buf[..got]);
                for m in cmsg.drain() {
                    if let RecvAncillaryMessage::ScmRights(fds) = m {
                        self.out_fds.extend(fds);
                    }
                }
            }
            let fds: Vec<_> = self.out_fds.iter().map(|f| f.as_fd()).collect();
            let mut space = vec![MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(fds.len()))];
            let mut cmsg = SendAncillaryBuffer::new(&mut space);
            if !fds.is_empty() {
                cmsg.push(SendAncillaryMessage::ScmRights(&fds));
            }
            match rustix::net::sendmsg(
                &self.peer,
                &[IoSlice::new(&self.out)],
                &mut cmsg,
                SendFlags::NOSIGNAL | SendFlags::DONTWAIT,
            ) {
                Ok(n) => {
                    self.out.drain(..n);
                    self.out_fds.clear();
                }
                Err(Errno::AGAIN) => return Ok(false),
                Err(e) => return Err(e.into()),
            }
        }
    }
}

/// Requests one `pump` handles: a faster sender leaves the rest for a later turn, so outputs and
/// other clients get theirs.
const BATCH: usize = 256;

/// How long a client may leave its socket full before it is dropped: reis keeps every event it
/// could not send, fds included.
const STALL_LIMIT: Duration = Duration::from_secs(3);

/// Input requests reis may hold for a client's frame; reis queues them without bound.
const MAX_UNFRAMED: usize = 4096;

/// Each bind that changes a client's devices tells power and privacy, which log and redraw. A
/// client changing them again within this gap waits it out before it is read again.
const REBIND_GAP: Duration = Duration::from_millis(50);

/// A request reis holds on its device until a frame commits it.
fn awaits_frame(req: &eis::Request) -> bool {
    use eis::Request as R;
    matches!(
        req,
        R::Pointer(..)
            | R::PointerAbsolute(..)
            | R::Scroll(..)
            | R::Button(..)
            | R::Keyboard(..)
            | R::Touchscreen(..)
            | R::Text(..)
    )
}

/// A request a frame committed: what [`awaits_frame`] counted in comes out as one of these.
fn framed(r: &EisRequest) -> bool {
    use EisRequest as R;
    matches!(
        r,
        R::PointerMotion(_)
            | R::PointerMotionAbsolute(_)
            | R::Button(_)
            | R::ScrollDelta(_)
            | R::ScrollStop(_)
            | R::ScrollCancel(_)
            | R::ScrollDiscrete(_)
            | R::KeyboardKey(_)
            | R::TouchDown(_)
            | R::TouchUp(_)
            | R::TouchMotion(_)
            | R::TouchCancel(_)
            | R::TextKeysym(_)
            | R::TextUtf8(_)
    )
}

fn connected(
    client: &mut EisClient,
    resp: reis::handshake::EisHandshakeResp,
) -> Result<(), String> {
    let want = match client.kind {
        Kind::Sender => eis::handshake::ContextType::Sender,
        Kind::Receiver => eis::handshake::ContextType::Receiver,
    };
    if resp.context_type != want {
        return Err(format!(
            "client asked for {:?}, portal said {:?}",
            resp.context_type, client.kind
        ));
    }
    let conv = EisRequestConverter::new(&client.context, resp, 1);
    let handle = conv.handle().clone();
    if !handle.has_interface("ei_seat") || !handle.has_interface("ei_device") {
        return Err("client lacks ei_seat or ei_device".into());
    }
    client.phase = Phase::Connected(conv);
    client.seat = Some(handle.add_seat(Some("default"), client.allowed));
    log::info!(
        "eis: {:?} client {:?} connected",
        client.kind,
        handle.name()
    );
    Ok(())
}

impl State {
    /// A remote desktop session drives this desktop: some `present` sender has a bound seat with
    /// at least one device. Other senders and InputCapture receivers do not count.
    pub fn remote_controlled(&self) -> bool {
        self.inputproto
            .eis
            .clients
            .iter()
            .any(|c| c.present && c.seat.is_some() && c.devices.is_some())
    }

    pub fn eis_connect(
        &mut self,
        fd: OwnedFd,
        kind: Kind,
        present: bool,
        capture: Option<CaptureId>,
        devices: u32,
        app: String,
    ) -> Result<EisId, String> {
        let stream = UnixStream::from(fd);
        refuse_fds(&stream).map_err(|e| format!("cannot refuse fds on the EIS socket: {e}"))?;
        let (relay, context, handshaker) = open(stream)?;
        let watched = relay
            .peer
            .try_clone()
            .map_err(|e| format!("cannot watch the EIS socket: {e}"))?;
        let st = &mut self.inputproto.eis;
        st.next_id += 1;
        let id = EisId(st.next_id);
        let source = self
            .handle
            .insert_source(
                Generic::new(watched, Interest::READ, Mode::Level),
                move |ready, _, state: &mut State| {
                    if ready.error {
                        state.eis_disconnect(id);
                    } else if ready.readable {
                        state.eis_service(id);
                    }
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|e| format!("cannot watch the EIS socket: {}", e.error))?;
        self.inputproto.eis.clients.push(EisClient {
            id,
            kind,
            present: present && kind == Kind::Sender,
            app,
            answers_prompts: false,
            allowed: allowed_caps(devices),
            capture,
            context,
            relay,
            phase: Phase::Handshake(handshaker),
            seat: None,
            devices: None,
            pressed_keys: Vec::new(),
            pressed_buttons: Vec::new(),
            source,
            writer: None,
            stall: None,
            retry: None,
            backlog: false,
            unframed: 0,
            closing: false,
            rebound: None,
            paused: false,
        });
        log::info!("eis: new {kind:?} client");
        Ok(id)
    }

    pub fn eis_disconnect(&mut self, id: EisId) {
        let Some(c) = self.inputproto.eis.get(id) else {
            return;
        };
        let capture = c.capture.filter(|_| c.kind == Kind::Receiver);
        self.eis_release_held(id);
        if let Some(cap) = capture {
            self.capture_receiver_gone(cap);
        }
        let clients = &mut self.inputproto.eis.clients;
        let Some(i) = clients.iter().position(|c| c.id == id) else {
            return;
        };
        let mut c = clients.remove(i);
        for t in [Some(c.source), c.writer, c.stall, c.retry]
            .into_iter()
            .flatten()
        {
            self.handle.remove(t);
        }
        if let Phase::Connected(conv) = &c.phase {
            conv.handle()
                .disconnected(eis::connection::DisconnectReason::Disconnected, None);
            let _ = c.relay.forward();
        }
        log::info!("eis: {:?} client gone", c.kind);
        crate::power::remote_control_changed(self);
        crate::privacy::control_changed(self);
    }

    /// Disconnect every sender, releasing nothing it holds; a wake forgets what it swallowed of
    /// theirs.
    pub fn eis_revoke_senders(&mut self) {
        let clients = &mut self.inputproto.eis.clients;
        let senders: Vec<EisId> = (clients.iter_mut())
            .filter(|c| c.kind == Kind::Sender)
            .map(|c| {
                c.pressed_keys.clear();
                c.pressed_buttons.clear();
                c.id
            })
            .collect();
        for id in senders {
            self.eis_disconnect(id);
        }
        crate::wake::forget_held(self, Some(InputSource::Remote));
        crate::wake::forget_held(self, Some(InputSource::App));
    }

    /// Disconnect every sender of app `app`, letting go of what it holds.
    pub fn eis_disconnect_app(&mut self, app: &str) {
        let senders: Vec<EisId> = (self.inputproto.eis.clients.iter())
            .filter(|c| c.kind == Kind::Sender && c.source() == InputSource::App && c.app == app)
            .map(|c| c.id)
            .collect();
        for id in senders {
            self.eis_disconnect(id);
        }
    }

    /// Let go of every key and button the apps' senders and keys objects hold.
    pub fn app_input_release_held(&mut self) {
        let senders: Vec<EisId> = (self.inputproto.eis.clients.iter())
            .filter(|c| c.kind == Kind::Sender && c.source() == InputSource::App)
            .map(|c| c.id)
            .collect();
        for id in senders {
            self.eis_release_held(id);
        }
        self.keys_release_apps();
    }

    /// Remove `id`'s devices, first letting go of what it holds: libei drops a release sent on
    /// a removed device, so the seat would keep the key down.
    fn eis_remove_devices(&mut self, id: EisId) {
        self.eis_release_held(id);
        let Some(c) = self.inputproto.eis.get_mut(id) else {
            return;
        };
        // Removing a device drops what reis held for its frame.
        c.unframed = 0;
        if let Some(d) = c.devices.take() {
            d.remove_all();
        }
    }

    fn eis_release_held(&mut self, id: EisId) {
        let Some(c) = self.inputproto.eis.get_mut(id) else {
            return;
        };
        let buttons = std::mem::take(&mut c.pressed_buttons);
        let keys = std::mem::take(&mut c.pressed_keys);
        let time = InputTime::now();
        let source = c.source();
        self.with_session(source, Some(AppSession::Eis(id)), |s| {
            for b in buttons {
                s.handle_button(b, ButtonState::Released, time);
            }
            for k in keys {
                s.handle_key(evdev_key(k), false, time);
            }
        });
    }

    fn eis_service(&mut self, id: EisId) {
        if let Err(e) = self.eis_pump(id) {
            log::info!("eis: {e}");
            self.eis_disconnect(id);
        }
    }

    /// Reads up to `READ_CAP` bytes and acts on up to `BATCH` requests; a bind ends the batch. Past
    /// the budget the socket stays unread, so the sender blocks, and a timer fires for the rest. A
    /// client whose socket is full is not read until it drains. An error means the client is done.
    fn eis_pump(&mut self, id: EisId) -> Result<(), String> {
        let Some(c) = self.inputproto.eis.get_mut(id) else {
            return Ok(());
        };
        if c.writer.is_some() || c.closing {
            return Ok(());
        }
        if c.paused {
            let _ = self.handle.disable(&c.source);
            return Ok(());
        }
        if !c.backlog {
            c.relay.fill(&c.context).map_err(|e| format!("read: {e}"))?;
        }
        let mut budget = BATCH;
        let backlog = loop {
            if budget == 0 {
                break true;
            }
            budget -= 1;
            let Some(c) = self.inputproto.eis.get_mut(id) else {
                return Ok(());
            };
            let queued = match &mut c.phase {
                // What the converter made of earlier requests goes first.
                Phase::Connected(conv) => conv.next_request(),
                Phase::Handshake(_) => None,
            };
            if let Some(r) = queued {
                match r {
                    EisRequest::Disconnect => return Err("client disconnected".into()),
                    // A bind can remake every device, keymap included.
                    EisRequest::Bind(_) => budget = 0,
                    _ if framed(&r) => c.unframed = c.unframed.saturating_sub(1),
                    _ => {}
                }
                self.eis_handle(id, r);
                continue;
            }
            let Some(result) = c.context.pending_request() else {
                break false;
            };
            let req = match (result, &mut c.phase) {
                (reis::PendingRequestResult::Request(r), _) => r,
                (reis::PendingRequestResult::ParseError(e), _) => {
                    return Err(format!("parse: {e}"));
                }
                (reis::PendingRequestResult::InvalidObject(id), Phase::Handshake(_)) => {
                    return Err(format!("invalid object {id} in handshake"));
                }
                (reis::PendingRequestResult::InvalidObject(id), Phase::Connected(_)) => {
                    log::debug!("eis: unknown object {id}");
                    continue;
                }
            };
            let done = match &mut c.phase {
                Phase::Handshake(hs) => hs
                    .handle_request(req)
                    .map_err(|e| format!("handshake: {e}"))?,
                Phase::Connected(conv) => {
                    if awaits_frame(&req) {
                        c.unframed += 1;
                        if c.unframed > MAX_UNFRAMED {
                            return Err(format!("{MAX_UNFRAMED} requests never framed"));
                        }
                    }
                    conv.handle_request(req)
                        .map_err(|e| format!("request: {e}"))?;
                    None
                }
            };
            if let Some(resp) = done {
                connected(c, resp)?;
            }
        };
        let Some(c) = self.inputproto.eis.get_mut(id) else {
            return Ok(());
        };
        c.backlog = backlog;
        self.eis_flush(id);
        self.eis_retry_backlog(id);
        Ok(())
    }

    /// Pump `id` again in 1 ms, or `REBIND_GAP` when paused, while reis holds requests a full
    /// batch left and its socket has room.
    fn eis_retry_backlog(&mut self, id: EisId) {
        let Some(c) = self.inputproto.eis.get_mut(id) else {
            return;
        };
        if !c.backlog || c.retry.is_some() || c.writer.is_some() || c.closing {
            return;
        }
        let delay = if c.paused {
            let _ = self.handle.disable(&c.source);
            REBIND_GAP
        } else {
            Duration::from_millis(1)
        };
        let retry = self.handle.insert_source(
            Timer::from_duration(delay),
            move |_, _, state: &mut State| {
                if let Some(c) = state.inputproto.eis.get_mut(id) {
                    c.retry = None;
                    if std::mem::take(&mut c.paused) && c.writer.is_none() {
                        let _ = state.handle.enable(&c.source);
                    }
                    state.eis_service(id);
                }
                TimeoutAction::Drop
            },
        );
        c.retry = retry.ok();
    }

    /// True when all of it went out. A full socket stops reading the client until it drains, for at
    /// most `STALL_LIMIT`; a failed write drops it.
    pub fn eis_flush(&mut self, id: EisId) -> bool {
        let Some(c) = self.inputproto.eis.get_mut(id) else {
            return false;
        };
        if c.closing {
            return false;
        }
        let result = c.write_out();
        match result {
            Ok(true) => return true,
            Ok(false) if c.writer.is_some() => return false,
            Ok(false) => {}
            Err(e) => {
                self.eis_close(id, &format!("write: {e}"));
                return false;
            }
        }
        let Ok(watched) = c.relay.peer.try_clone() else {
            self.eis_close(id, "cannot watch the EIS socket");
            return false;
        };
        let writer = self.handle.insert_source(
            Generic::new(watched, Interest::WRITE, Mode::Level),
            move |_, _, state: &mut State| Ok(state.eis_writable(id)),
        );
        let stall = self.handle.insert_source(
            Timer::from_duration(STALL_LIMIT),
            move |_, _, state: &mut State| {
                if let Some(c) = state.inputproto.eis.get_mut(id) {
                    c.stall = None;
                    log::info!("eis: {:?} client stopped reading", c.kind);
                    state.eis_disconnect(id);
                }
                TimeoutAction::Drop
            },
        );
        let Some(c) = self.inputproto.eis.get_mut(id) else {
            return false;
        };
        let _ = self.handle.disable(&c.source);
        c.writer = writer.ok();
        c.stall = stall.ok();
        false
    }

    fn eis_writable(&mut self, id: EisId) -> PostAction {
        let Some(c) = self.inputproto.eis.get_mut(id) else {
            return PostAction::Remove;
        };
        match c.write_out() {
            Ok(false) => return PostAction::Continue,
            Ok(true) => {}
            Err(e) => {
                c.writer = None;
                self.eis_close(id, &format!("write: {e}"));
                return PostAction::Remove;
            }
        }
        c.writer = None;
        if let Some(t) = c.stall.take() {
            self.handle.remove(t);
        }
        let _ = self.handle.enable(&c.source);
        self.eis_retry_backlog(id);
        PostAction::Remove
    }

    /// Let `id` go on the next idle turn: a write can fail deep in a capture's release, which
    /// a disconnect would reenter.
    fn eis_close(&mut self, id: EisId, why: &str) {
        let Some(c) = self.inputproto.eis.get_mut(id) else {
            return;
        };
        if std::mem::replace(&mut c.closing, true) {
            return;
        }
        log::info!("eis: {why}");
        self.handle
            .insert_idle(move |state| state.eis_disconnect(id));
    }

    fn eis_handle(&mut self, id: EisId, r: EisRequest) {
        match r {
            EisRequest::Bind(b) => {
                let Some(c) = self.inputproto.eis.get(id) else {
                    return;
                };
                let caps = b.capabilities & c.allowed;
                if caps == c.devices.as_ref().map_or(BitFlags::empty(), |d| d.caps) {
                    return;
                }
                // libei's unbind is a bind with no capabilities, and a re-bind with others must not
                // leave the old devices behind.
                self.eis_remove_devices(id);
                let devices = self.eis_make_devices(&b.seat, caps);
                if let Some(c) = self.inputproto.eis.get_mut(id) {
                    c.devices = (!devices.is_empty()).then_some(devices);
                    let now = Instant::now();
                    c.paused = c.rebound.is_some_and(|t| now - t < REBIND_GAP);
                    c.rebound = Some(now);
                }
                self.eis_send_modifiers(id);
                crate::power::remote_control_changed(self);
                crate::privacy::control_changed(self);
            }
            EisRequest::DeviceClosed(_) => {
                self.eis_remove_devices(id);
                crate::power::remote_control_changed(self);
                crate::privacy::control_changed(self);
            }
            other => self.eis_inject(id, other),
        }
    }

    /// The source is the sender's ([`EisClient::source`]) throughout: a RemoteDesktop sender drives
    /// this desktop, so it reaches local clients even while an InputCapture holds the devices.
    fn eis_inject(&mut self, id: EisId, r: EisRequest) {
        let Some(c) = self.inputproto.eis.get(id) else {
            return;
        };
        if c.kind != Kind::Sender {
            log::debug!("eis: receiver sent {r:?}");
            return;
        }
        let source = c.source();
        // The lock let go of what apps held as it engaged (`app_input_release_held`).
        if source == InputSource::App && self.app_input_locked() {
            log::debug!("eis: an app's {r:?} dropped under the lock");
            return;
        }
        self.with_session(source, Some(AppSession::Eis(id)), |s| {
            match &r {
                EisRequest::KeyboardKey(k) => {
                    let pressed = k.state == eis::keyboard::KeyState::Press;
                    crate::idle::key_activity(s, evdev_key(k.key), pressed);
                }
                // It follows each input, a release that is no activity too.
                EisRequest::Frame(_) => {}
                _ => crate::idle::notify_activity(s),
            }
            s.eis_inject_inner(id, r);
        });
    }

    fn eis_inject_inner(&mut self, id: EisId, r: EisRequest) {
        let time = InputTime::now();
        match r {
            EisRequest::PointerMotion(m) if !(m.dx.is_finite() && m.dy.is_finite()) => {
                log::debug!("eis: ignoring a motion by {}, {}", m.dx, m.dy);
            }
            EisRequest::PointerMotionAbsolute(m)
                if !(m.dx_absolute.is_finite() && m.dy_absolute.is_finite()) =>
            {
                log::debug!(
                    "eis: ignoring a motion to {}, {}",
                    m.dx_absolute,
                    m.dy_absolute
                );
            }
            EisRequest::ScrollDelta(s) if !(s.dx.is_finite() && s.dy.is_finite()) => {
                log::debug!("eis: ignoring a scroll by {}, {}", s.dx, s.dy);
            }
            EisRequest::PointerMotion(m) => {
                let delta: Point<f64, Logical> = (m.dx as f64, m.dy as f64).into();
                let pos = self.pointer_location() + delta;
                self.pointer_to(pos, time);
            }
            EisRequest::PointerMotionAbsolute(m) => {
                let pos = (m.dx_absolute as f64, m.dy_absolute as f64).into();
                self.pointer_to(pos, time);
            }
            EisRequest::Button(b) => {
                let pressed = b.state == eis::button::ButtonState::Press;
                let Some(c) = self.inputproto.eis.get_mut(id) else {
                    return;
                };
                if !track(&mut c.pressed_buttons, BUTTONS, b.button, pressed) {
                    log::debug!("eis: ignoring button {:#x}", b.button);
                    return;
                }
                let state = if pressed {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                };
                self.handle_button(b.button, state, time);
            }
            EisRequest::ScrollDelta(s) => {
                let mut frame = AxisFrame::new(time).source(AxisSource::Continuous);
                if s.dx != 0.0 {
                    frame = frame.value(Axis::Horizontal, s.dx as f64);
                }
                if s.dy != 0.0 {
                    frame = frame.value(Axis::Vertical, s.dy as f64);
                }
                self.eis_axis(frame);
            }
            EisRequest::ScrollDiscrete(s) => {
                // libei's discrete unit is 120 per notch, the same as
                // Wayland's v120.
                let mut frame = AxisFrame::new(time).source(AxisSource::Wheel);
                for (axis, d) in [
                    (Axis::Horizontal, s.discrete_dx),
                    (Axis::Vertical, s.discrete_dy),
                ] {
                    if d != 0 {
                        frame = frame.value(axis, d as f64 / 120.0 * 15.0).v120(axis, d);
                    }
                }
                if frame.axis != (0.0, 0.0) {
                    self.handle_wheel(frame);
                }
            }
            EisRequest::ScrollStop(_) | EisRequest::ScrollCancel(_) => {
                // A sender's scroll carries no finger source, so a stop
                // has nothing to end.
            }
            EisRequest::KeyboardKey(k) => {
                let pressed = k.state == eis::keyboard::KeyState::Press;
                let Some(c) = self.inputproto.eis.get_mut(id) else {
                    return;
                };
                if !track(&mut c.pressed_keys, KEYS, k.key, pressed) {
                    log::debug!("eis: ignoring keycode {}", k.key);
                    return;
                }
                self.handle_key(evdev_key(k.key), pressed, time);
            }
            EisRequest::TextKeysym(t) => {
                if t.state == eis::keyboard::KeyState::Press {
                    self.eis_type_keysym(t.keysym, time);
                }
            }
            EisRequest::TextUtf8(t) => self.eis_type_text(&t.text),
            // Every motion, button and scroll above ends its own frame.
            EisRequest::Frame(_) => {}
            other => log::debug!("eis: ignoring {other:?}"),
        }
    }

    /// A keysym typed as a tap of an unshifted key that gives it under the locks and modifiers
    /// in force, else as text: no key of the layout needs to give it.
    fn eis_type_keysym(&mut self, sym: u32, time: InputTime) {
        if let Some(code) = self.eis_key_giving(sym) {
            self.handle_key(evdev_key(code), true, time);
            self.handle_key(evdev_key(code), false, time);
            return;
        }
        let point = xkb::keysym_to_utf32(sym.into());
        match char::from_u32(point).filter(|c| !c.is_control()) {
            Some(c) => self.eis_type_text(c.encode_utf8(&mut [0; 4])),
            None => log::debug!("eis: no text for keysym {sym:#x}"),
        }
    }

    pub(crate) fn eis_key_giving(&mut self, sym: u32) -> Option<u32> {
        let mods = self.held_mods();
        if let Some(code) = self.shortcut_key_for_sym(sym, mods) {
            return Some(code);
        }
        let Some((code, 0)) = self.key_for_sym(sym, mods) else {
            return None;
        };
        let keyboard = self.seat.get_keyboard()?;
        let gives = keyboard.with_xkb_state(self, |ctx| {
            let xkb = ctx.xkb().lock().unwrap();
            // SAFETY: the state is only read here; no reference to it outlives the lock.
            unsafe { xkb.state() }
                .key_get_one_sym(evdev_key(code))
                .raw()
        });
        (gives == sym).then_some(code)
    }

    /// Text goes where a key typing it would: the focused client or a field of Reprise's, the
    /// lock's or the login screen's. It counts as one key, dropped or not, as a key does.
    fn eis_type_text(&mut self, text: &str) {
        let Some(first) = text.chars().next() else {
            return;
        };
        let sym = xkb::utf32_to_keysym(u32::from(first)).raw();
        let mods = (self.seat.get_keyboard()).map_or(0, |k| crate::keys::mask(&k.modifier_state()));
        let press = crate::keyboard::key_press(vec![sym], mods, true);
        let globals = self.global_binds();
        let route =
            crate::keyroute::route(&self.key_modes(), &press, &self.config.keybinds, &globals);
        if self.consent_refuses_text(&route.route) {
            log::debug!("eis: text kept from a consent prompt");
            self.count_key(None);
            return;
        }
        let to_client = route.route == KeyRoute::Client;
        match route.route {
            KeyRoute::Client => self.type_text(text),
            KeyRoute::Lock => crate::lockview::type_text(self, text),
            KeyRoute::Greeter => crate::greeterview::type_text(self, text),
            route => match crate::imefield::field_editor(&route) {
                Some(editor) => self.field_edits(editor, vec![EditKey::Insert(text.into())]),
                None => log::debug!("eis: text dropped on {route:?}"),
            },
        }
        // Asked once typed: typing gives a client its withheld keyboard back.
        let to = (self.client_hearing_keys())
            .filter(|_| to_client)
            .and_then(|s| smithay::reexports::wayland_server::Resource::client(&s));
        self.count_key(to.as_ref());
    }

    /// Tell sender `id`'s keyboard the seat's modifiers; a sender keeps its lock keys in step
    /// with them.
    fn eis_send_modifiers(&mut self, id: EisId) {
        let Some(m) = self
            .seat
            .get_keyboard()
            .map(|k| k.modifier_state().serialized)
        else {
            return;
        };
        let Some(c) = self.inputproto.eis.get(id) else {
            return;
        };
        let keyboard = (c.devices.as_ref())
            .and_then(|d| d.keyboard.as_ref())
            .and_then(|d| d.interface::<eis::Keyboard>());
        let (Kind::Sender, Phase::Connected(conv), Some(keyboard)) = (c.kind, &c.phase, keyboard)
        else {
            return;
        };
        conv.handle().with_next_serial(|serial| {
            keyboard.modifiers(serial, m.depressed, m.locked, m.latched, m.layout_effective)
        });
        self.eis_flush(id);
    }

    pub fn eis_modifiers_changed(&mut self) {
        let ids: Vec<EisId> = self.inputproto.eis.clients.iter().map(|c| c.id).collect();
        for id in ids {
            self.eis_send_modifiers(id);
        }
    }

    fn eis_axis(&mut self, frame: AxisFrame) {
        if frame.axis == (0.0, 0.0) {
            return;
        }
        self.handle_axis(frame);
    }

    fn eis_make_devices(&mut self, seat: &Seat, caps: BitFlags<DeviceCapability>) -> Devices {
        let plan = device_plan(caps);
        let pointer = plan.pointer.map(|rel| {
            seat.add_device(
                Some("Reprise pointer"),
                eis::device::DeviceType::Virtual,
                rel,
                |_| {},
            )
        });
        let pointer_abs = plan.pointer_abs.map(|abs| {
            let outputs = self.eis_regions();
            seat.add_device(
                Some("Reprise absolute pointer"),
                eis::device::DeviceType::Virtual,
                abs,
                |dev| {
                    for (name, r, scale) in &outputs {
                        dev.device().region_mapping_id(name);
                        dev.device().region(
                            r.loc.x as u32,
                            r.loc.y as u32,
                            r.size.w as u32,
                            r.size.h as u32,
                            *scale,
                        );
                    }
                },
            )
        });
        let keyboard = plan.keyboard.then(|| {
            let keymap = self.keymap_fd();
            seat.add_device(
                Some("Reprise keyboard"),
                eis::device::DeviceType::Virtual,
                caps & (DeviceCapability::Keyboard | DeviceCapability::Text),
                |dev| {
                    if let (Some((fd, size)), Some(kb)) = (keymap, dev.interface::<eis::Keyboard>())
                    {
                        kb.keymap(eis::keyboard::KeymapType::Xkb, size, fd);
                    }
                },
            )
        });
        let devices = Devices {
            pointer,
            pointer_abs,
            keyboard,
            caps,
        };
        for d in devices.iter() {
            d.resumed();
        }
        devices
    }

    /// Made on first use after `eis_readvertise`. The size counts the trailing NUL: the client
    /// hands the mapping straight to `xkb_keymap_new_from_string`.
    fn keymap_fd(&mut self) -> Option<(BorrowedFd<'_>, u32)> {
        use smithay::input::keyboard::xkb;
        if self.inputproto.eis.keymap.is_none() {
            let keyboard = self.seat.get_keyboard()?;
            let text = keyboard.with_xkb_state(self, |ctx| {
                let xkb = ctx.xkb().lock().unwrap();
                // SAFETY: the keymap is only read here; no reference to it outlives the lock.
                unsafe { xkb.keymap() }.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
            });
            let mut bytes = text.into_bytes();
            bytes.push(0);
            let fd = sealed_memfd(&bytes)?;
            self.inputproto.eis.keymap = Some((fd, bytes.len() as u32));
        }
        let (fd, size) = self.inputproto.eis.keymap.as_ref()?;
        Some((fd.as_fd(), *size))
    }

    /// The outputs an absolute pointer maps to, with their boxes and scales: the desktop side's
    /// (`console::on_desk`).
    pub(crate) fn eis_regions(&self) -> Vec<(String, Rectangle<i32, Logical>, f32)> {
        self.scene
            .outputs()
            .iter()
            .filter(|o| crate::console::on_desk(self, o))
            .filter_map(|o| {
                let r = reprisescene::output_rect(o)?;
                let scale = o.current_scale().fractional_scale() as f32;
                Some((o.name(), r, scale))
            })
            .filter(|(name, r, _)| {
                // libei regions are unsigned, and ScreenCast streams share these
                // mapping ids: an output at a negative coordinate gets no region.
                if r.loc.x < 0 || r.loc.y < 0 {
                    log::warn!(
                        "eis: output {name} at ({}, {}) has no region",
                        r.loc.x,
                        r.loc.y
                    );
                    return false;
                }
                r.size.w > 0 && r.size.h > 0
            })
            .collect()
    }

    /// libei sends a keymap and regions once, at device creation, so a keymap or
    /// layout change needs fresh devices.
    pub fn eis_readvertise(&mut self) {
        self.inputproto.eis.keymap = None;
        let ids: Vec<EisId> = self.inputproto.eis.clients.iter().map(|c| c.id).collect();
        for id in ids {
            let Some(c) = self.inputproto.eis.get_mut(id) else {
                continue;
            };
            let Some(seat) = c.seat.clone() else {
                continue;
            };
            if let Some(caps) = c.devices.as_ref().map(|d| d.caps) {
                let capture = c.capture.filter(|_| c.kind == Kind::Receiver);
                self.eis_remove_devices(id);
                let devices = self.eis_make_devices(&seat, caps);
                if let Some(c) = self.inputproto.eis.get_mut(id) {
                    c.devices = Some(devices);
                }
                if let Some(cap) = capture {
                    self.capture_devices_replaced(cap);
                }
                self.eis_send_modifiers(id);
            }
            self.eis_flush(id);
        }
    }
}

pub(crate) fn evdev_key(code: u32) -> Keycode {
    Keycode::new(code + 8)
}

pub(crate) fn sealed_memfd(bytes: &[u8]) -> Option<OwnedFd> {
    let name = c"reprise-keymap";
    // SAFETY: `name` is a NUL-terminated C string literal.
    let raw =
        unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if raw < 0 {
        return None;
    }
    // SAFETY: memfd_create succeeded, so `raw` is an open fd nothing else owns.
    let mut file = unsafe { std::fs::File::from_raw_fd(raw) };
    std::io::Write::write_all(&mut file, bytes).ok()?;
    let fd = OwnedFd::from(file);
    // SAFETY: `raw` is open, owned by `fd`.
    let sealed = unsafe {
        libc::fcntl(
            raw,
            libc::F_ADD_SEALS,
            libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE | libc::F_SEAL_SEAL,
        )
    };
    if sealed < 0 {
        return None;
    }
    Some(fd)
}

pub(crate) const KEYS: RangeInclusive<u32> = 0..=0x2ff;
pub(crate) const BUTTONS: RangeInclusive<u32> = 0x100..=0x117;
const MAX_HELD: usize = 32;

/// Notes `code` down or up in `held`, and says whether it goes on to the seat: not when it is
/// outside `valid`, a press past [`MAX_HELD`], or a release of a code `held` lacks.
pub(crate) fn track(
    held: &mut Vec<u32>,
    valid: RangeInclusive<u32>,
    code: u32,
    pressed: bool,
) -> bool {
    if !valid.contains(&code) {
        return false;
    }
    if !pressed {
        let Some(i) = held.iter().position(|&x| x == code) else {
            return false;
        };
        held.remove(i);
    } else if !held.contains(&code) {
        if held.len() >= MAX_HELD {
            return false;
        }
        held.push(code);
    }
    true
}

pub fn allowed_caps(devices: u32) -> BitFlags<DeviceCapability> {
    use crate::inputproto::{DEVICE_KEYBOARD, DEVICE_POINTER};
    let mut caps = BitFlags::empty();
    if devices & DEVICE_KEYBOARD != 0 {
        caps |= DeviceCapability::Keyboard | DeviceCapability::Text;
    }
    if devices & DEVICE_POINTER != 0 {
        caps |= DeviceCapability::Pointer
            | DeviceCapability::PointerAbsolute
            | DeviceCapability::Button
            | DeviceCapability::Scroll;
    }
    caps
}

#[derive(Debug, PartialEq, Eq)]
struct DevicePlan {
    pointer: Option<BitFlags<DeviceCapability>>,
    pointer_abs: Option<BitFlags<DeviceCapability>>,
    keyboard: bool,
}

fn device_plan(caps: BitFlags<DeviceCapability>) -> DevicePlan {
    let rel =
        caps & (DeviceCapability::Pointer | DeviceCapability::Button | DeviceCapability::Scroll);
    let abs = caps
        & (DeviceCapability::PointerAbsolute | DeviceCapability::Button | DeviceCapability::Scroll);
    DevicePlan {
        pointer: (!rel.is_empty()).then_some(rel),
        pointer_abs: caps
            .contains(DeviceCapability::PointerAbsolute)
            .then_some(abs),
        keyboard: caps.contains(DeviceCapability::Keyboard),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remotekeys::Pointer;

    fn send_byte(sock: &UnixStream, fd: Option<c_int>) -> std::io::Result<()> {
        let mut byte = [0u8; 1];
        let mut iov = libc::iovec {
            iov_base: byte.as_mut_ptr() as *mut libc::c_void,
            iov_len: 1,
        };
        let mut cmsg = [0u64; 4];
        // SAFETY: an all-zero msghdr is valid; every pointer set below outlives
        // the sendmsg call, and the cmsg buffer is large enough for one fd.
        let r = unsafe {
            let mut msg: libc::msghdr = std::mem::zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            if let Some(fd) = fd {
                msg.msg_control = cmsg.as_mut_ptr() as *mut libc::c_void;
                msg.msg_controllen = libc::CMSG_SPACE(size_of::<c_int>() as u32) as usize;
                let h = libc::CMSG_FIRSTHDR(&msg);
                (*h).cmsg_level = libc::SOL_SOCKET;
                (*h).cmsg_type = libc::SCM_RIGHTS;
                (*h).cmsg_len = libc::CMSG_LEN(size_of::<c_int>() as u32) as usize;
                std::ptr::write_unaligned(libc::CMSG_DATA(h) as *mut c_int, fd);
            }
            libc::sendmsg(sock.as_raw_fd(), &msg, libc::MSG_NOSIGNAL)
        };
        if r < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Counted by link name, so fds other tests open meanwhile do not count.
    fn fds_to(target: &std::path::Path) -> usize {
        std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(|e| std::fs::read_link(e.ok()?.path()).ok())
            .filter(|l| l == target)
            .count()
    }

    #[test]
    fn an_eis_socket_refuses_fds_from_its_peer() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        refuse_fds(&ours).unwrap();
        let context = eis::Context::new(ours).unwrap();
        let name = c"eis-refuses-fds";
        // SAFETY: `name` is a NUL-terminated C string literal.
        let raw = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
        assert!(raw >= 0, "memfd_create");
        // SAFETY: `raw` is a fresh fd nothing else owns.
        let payload = unsafe { OwnedFd::from_raw_fd(raw) };
        let target = std::fs::read_link(format!("/proc/self/fd/{}", payload.as_raw_fd())).unwrap();
        for _ in 0..64 {
            let err = send_byte(&theirs, Some(payload.as_raw_fd())).unwrap_err();
            assert_eq!(err.raw_os_error(), Some(libc::EPERM));
        }
        send_byte(&theirs, None).unwrap();
        assert_eq!(context.read().unwrap(), 1);
        assert_eq!(fds_to(&target), 1, "only the payload's own fd is open");
    }

    fn relay() -> (UnixStream, Relay, eis::Context) {
        let (client, ours) = UnixStream::pair().unwrap();
        let (relay, theirs) = Relay::new(ours).unwrap();
        (client, relay, eis::Context::new(theirs).unwrap())
    }

    #[test]
    fn a_fill_hands_reis_at_most_read_cap_bytes() {
        use std::io::Write;
        let (mut client, relay, context) = relay();
        client.write_all(&[0u8; 3 * READ_CAP]).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        for _ in 0..3 {
            assert_eq!(relay.fill(&context).unwrap(), READ_CAP);
            assert_eq!(context.read().unwrap(), 0, "the pair holds nothing more");
        }
        let eof = relay.fill(&context).unwrap_err();
        assert_eq!(eof.kind(), std::io::ErrorKind::UnexpectedEof);
    }

    fn recv_with_fds(sock: &UnixStream) -> (usize, Vec<OwnedFd>) {
        use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags};
        let mut buf = vec![0u8; 64 * 1024];
        let mut space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
        let mut cmsg = RecvAncillaryBuffer::new(&mut space);
        let r = rustix::net::recvmsg(
            sock,
            &mut [std::io::IoSliceMut::new(&mut buf)],
            &mut cmsg,
            RecvFlags::DONTWAIT,
        )
        .unwrap();
        let mut fds = Vec::new();
        for m in cmsg.drain() {
            if let RecvAncillaryMessage::ScmRights(f) = m {
                fds.extend(f);
            }
        }
        (r.bytes, fds)
    }

    #[test]
    fn a_new_client_gets_the_handshake_without_speaking_first() {
        let (client, ours) = UnixStream::pair().unwrap();
        client.set_nonblocking(true).unwrap();
        let _open = open(ours).unwrap();
        let mut buf = [0u8; 64];
        let n = std::io::Read::read(&mut &client, &mut buf)
            .expect("handshake_version waits on the client's socket");
        assert!(n >= 16, "one whole ei message, got {n} bytes");
    }

    #[test]
    fn a_forward_passes_bytes_and_fds_to_the_client() {
        let (client, ours) = UnixStream::pair().unwrap();
        let (mut relay, theirs) = Relay::new(ours).unwrap();
        let (a, _b) = UnixStream::pair().unwrap();
        send_byte(&theirs, Some(a.as_raw_fd())).unwrap();
        assert!(relay.forward().unwrap());
        let (n, fds) = recv_with_fds(&client);
        assert_eq!(n, 1);
        assert_eq!(fds.len(), 1, "one fd arrives with the byte");
    }

    #[test]
    fn a_full_client_socket_keeps_the_rest_until_it_has_room() {
        use std::io::{ErrorKind, Write};
        let (client, ours) = UnixStream::pair().unwrap();
        let (mut relay, mut theirs) = Relay::new(ours).unwrap();
        theirs.set_nonblocking(true).unwrap();
        let chunk = [7u8; 4096];
        let mut written = 0;
        loop {
            match theirs.write(&chunk) {
                Ok(n) => written += n,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if !relay.forward().unwrap() {
                        break;
                    }
                }
                Err(e) => panic!("{e}"),
            }
        }
        assert!(!relay.forward().unwrap(), "the client's socket is full");
        let mut received = 0;
        while received < written {
            received += recv_with_fds(&client).0;
            relay.forward().unwrap();
        }
        assert_eq!(received, written);
        assert!(relay.forward().unwrap());
    }

    #[test]
    fn a_keymap_memfd_is_sealed() {
        let fd = sealed_memfd(b"xkb_keymap {};\0").unwrap();
        // SAFETY: `fd` is an open memfd.
        let seals = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS) };
        let all = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE | libc::F_SEAL_SEAL;
        assert_eq!(seals & all, all);
        let size = std::fs::File::from(fd).metadata().unwrap().len();
        assert_eq!(size, 15);
    }

    #[test]
    fn a_pointer_only_bind_gets_the_relative_pointer_alone() {
        let plan = device_plan(
            DeviceCapability::Pointer | DeviceCapability::Button | DeviceCapability::Scroll,
        );
        assert_eq!(
            plan.pointer,
            Some(DeviceCapability::Pointer | DeviceCapability::Button | DeviceCapability::Scroll)
        );
        assert_eq!(plan.pointer_abs, None);
        assert!(!plan.keyboard);
    }

    #[test]
    fn a_keyboard_only_bind_gets_no_pointer() {
        let plan = device_plan(DeviceCapability::Keyboard.into());
        assert_eq!(plan.pointer, None);
        assert_eq!(plan.pointer_abs, None);
        assert!(plan.keyboard);
    }

    #[test]
    fn the_grant_mask_caps_what_a_bind_gets() {
        let pointer_only = allowed_caps(crate::inputproto::DEVICE_POINTER);
        assert!(!pointer_only.contains(DeviceCapability::Keyboard));
        let asked: BitFlags<DeviceCapability> =
            DeviceCapability::Keyboard | DeviceCapability::Pointer | DeviceCapability::Button;
        let plan = device_plan(asked & pointer_only);
        assert!(!plan.keyboard);
        assert!(plan.pointer.is_some());
        assert_eq!(allowed_caps(0), BitFlags::empty());
        assert!(
            allowed_caps(crate::inputproto::DEVICE_KEYBOARD | crate::inputproto::DEVICE_POINTER)
                .contains(DeviceCapability::PointerAbsolute | DeviceCapability::Keyboard)
        );
    }

    #[test]
    fn an_empty_bind_gets_nothing() {
        let plan = device_plan(BitFlags::empty());
        assert_eq!(plan.pointer, None);
        assert_eq!(plan.pointer_abs, None);
        assert!(!plan.keyboard);
    }

    #[test]
    fn an_absolute_bind_carries_the_button_and_scroll_caps() {
        let plan = device_plan(DeviceCapability::PointerAbsolute | DeviceCapability::Button);
        assert_eq!(plan.pointer, Some(DeviceCapability::Button.into()));
        assert_eq!(
            plan.pointer_abs,
            Some(DeviceCapability::PointerAbsolute | DeviceCapability::Button)
        );
        assert!(!plan.keyboard);
    }

    #[test]
    fn a_key_outside_key_max_is_dropped() {
        let mut held = Vec::new();
        assert!(!track(&mut held, KEYS, 0x300, true));
        assert!(!track(&mut held, KEYS, u32::MAX, true));
        assert!(held.is_empty());
        assert!(track(&mut held, KEYS, 30, true));
        assert_eq!(held, [30]);
    }

    #[test]
    fn a_button_outside_the_mouse_range_is_dropped() {
        let mut held = Vec::new();
        assert!(!track(&mut held, BUTTONS, 0xff, true));
        assert!(!track(&mut held, BUTTONS, 0x118, true));
        assert!(track(&mut held, BUTTONS, 0x110, true));
        assert!(track(&mut held, BUTTONS, 0x110, false));
        assert!(held.is_empty());
    }

    #[test]
    fn held_keys_stop_at_32_and_a_release_frees_a_slot() {
        let mut held = Vec::new();
        for code in 0..MAX_HELD as u32 {
            assert!(track(&mut held, KEYS, code, true));
        }
        assert!(!track(&mut held, KEYS, 100, true), "a 33rd key is dropped");
        assert!(
            track(&mut held, KEYS, 0, true),
            "a repeat press of a held key passes"
        );
        assert_eq!(held.len(), MAX_HELD);
        assert!(track(&mut held, KEYS, 0, false));
        assert!(track(&mut held, KEYS, 100, true));
        assert_eq!(held.len(), MAX_HELD);
    }

    fn sender_keyboard(
        h: &mut crate::harness::Harness,
    ) -> (crate::harness::EiPeer, reis::event::Device) {
        let mut peer = h.ei_keyboard(Kind::Sender);
        h.ei_hear(&mut peer);
        let keyboard = (peer.heard.iter())
            .find_map(|e| match e {
                reis::event::EiEvent::DeviceResumed(r) => Some(r.device.clone()),
                _ => None,
            })
            .expect("the keyboard is resumed");
        (peer, keyboard)
    }

    fn locked_mods(peer: &crate::harness::EiPeer) -> Vec<u32> {
        (peer.heard.iter())
            .filter_map(|e| match e {
                reis::event::EiEvent::KeyboardModifiers(m) => Some(m.locked),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_sender_keyboard_is_told_the_lock_keys() {
        let mut h = crate::harness::Harness::new();
        let (mut peer, _) = sender_keyboard(&mut h);
        assert_eq!(
            locked_mods(&peer),
            [0],
            "told nothing is locked as it binds"
        );
        h.key(58, true);
        h.key(58, false);
        h.ei_hear(&mut peer);
        assert_eq!(
            locked_mods(&peer).last(),
            Some(&(1 << 1)),
            "Caps Lock locks the Lock modifier"
        );
    }

    fn send_keysym(
        h: &mut crate::harness::Harness,
        peer: &crate::harness::EiPeer,
        device: &reis::event::Device,
        sym: u32,
    ) {
        let text = device
            .interface::<reis::ei::Text>()
            .expect("the keyboard has text");
        device.device().start_emulating(0, 0);
        for state in [
            reis::ei::keyboard::KeyState::Press,
            reis::ei::keyboard::KeyState::Released,
        ] {
            text.keysym(sym, state);
            device.device().frame(0, 0);
        }
        let _ = peer.context.flush();
        h.run_for(5);
    }

    #[test]
    fn a_text_keysym_a_key_gives_unshifted_taps_that_key() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let (peer, keyboard) = sender_keyboard(&mut h);
        h.roundtrip(&mut c);
        c.side.keys.clear();
        send_keysym(&mut h, &peer, &keyboard, 'a' as u32);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(30, true), (30, false)]);
    }

    #[test]
    fn a_text_keysym_no_key_gives_is_typed_as_text() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let (peer, keyboard) = sender_keyboard(&mut h);
        h.roundtrip(&mut c);
        c.side.keys.clear();
        send_keysym(&mut h, &peer, &keyboard, 0x0101_F600);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.keys,
            [(1, true), (1, false)],
            "the first key of a keymap made for the emoji"
        );
    }

    #[test]
    fn text_typed_remotely_counts_as_a_key_and_ends_a_closed_boxs_handover() {
        use crate::window::FIXED_DIALOG_TAG;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect_as(i32::MAX - 995);
        let editor = h.map_toplevel(&mut c, "test.app", 300, 200).id;
        let mut job = h.connect_as(i32::MAX - 996);
        let (peer, keyboard) = sender_keyboard(&mut h);
        for typed in [false, true] {
            let first = h.map_dialog(&mut job, "test.job", None, FIXED_DIALOG_TAG, (200, 100));
            h.state.focus_window(first.id);
            h.roundtrip(&mut job);
            job.destroy(first);
            h.roundtrip(&mut job);
            assert_eq!(h.state.focused, Some(editor), "the keyboard falls");
            if typed {
                let turns = h.state.turns.count();
                for ch in "бя".chars() {
                    send_keysym(&mut h, &peer, &keyboard, u32::from(ch) | 0x0100_0000);
                }
                let client = h.state.win(editor).and_then(|w| w.wl_client());
                let client = client.expect("the editor's client").id();
                assert_eq!(h.state.turns.last_to(), Some(Some(&client)));
                assert_eq!(h.state.turns.count(), turns + 1, "typing on is no turn");
            }
            let next = h.map_dialog(&mut job, "test.job", None, FIXED_DIALOG_TAG, (200, 100));
            let keeps = if typed { editor } else { next.id };
            assert_eq!(h.state.focused, Some(keeps), "typed: {typed}");
            h.state.focus_window(editor);
            job.destroy(next);
            h.roundtrip(&mut job);
        }
    }

    #[test]
    fn a_text_keysym_under_caps_lock_is_typed_as_text() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let (peer, keyboard) = sender_keyboard(&mut h);
        h.key(58, true);
        h.key(58, false);
        h.roundtrip(&mut c);
        c.side.keys.clear();
        send_keysym(&mut h, &peer, &keyboard, 'a' as u32);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.keys,
            [(1, true), (1, false)],
            "the first key of a keymap made for the a"
        );
    }

    #[test]
    fn remote_text_reaches_the_locker_holding_the_lock() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let (_lock, _surface) = h.map_lock_surface(&mut c);
        assert!(crate::sessionlock::holds_input(&h.state));
        let mut peer = h.ei_remote_session();
        h.ei_hear(&mut peer);
        let keyboard = resumed::<reis::ei::Text>(&peer);
        h.roundtrip(&mut c);
        c.side.keys.clear();
        send_keysym(&mut h, &peer, &keyboard, 0x0101_F600);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.keys,
            [(1, true), (1, false)],
            "the first key of a keymap made for the emoji"
        );
    }

    #[test]
    fn remote_text_goes_to_start_search_and_not_the_window_behind() {
        let mut config = crate::config::Config::default();
        config.startmenu_style = crate::config::StartMenuStyle::Glass;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let (peer, keyboard) = sender_keyboard(&mut h);
        h.roundtrip(&mut c);
        c.side.keys.clear();
        let bar = h.state.bars[0].tree;
        h.state.toggle_start(bar);
        for ch in "café".chars() {
            send_keysym(&mut h, &peer, &keyboard, u32::from(ch));
        }
        h.roundtrip(&mut c);
        let panel = h.state.start_panel.as_ref().expect("Start is open");
        assert_eq!(panel.model.query(), "café");
        assert_eq!(c.side.keys, [], "the window behind hears nothing");
    }

    fn resumed<I: reis::ei::Interface>(peer: &crate::harness::EiPeer) -> reis::event::Device {
        (peer.heard.iter())
            .find_map(|e| match e {
                reis::event::EiEvent::DeviceResumed(r) if r.device.interface::<I>().is_some() => {
                    Some(r.device.clone())
                }
                _ => None,
            })
            .expect("the device is resumed")
    }

    fn app_pointer(
        h: &mut crate::harness::Harness,
    ) -> (crate::harness::EiPeer, reis::event::Device) {
        let mut peer = h.ei_keyboard_as(Kind::Sender, false, crate::inputproto::DEVICE_POINTER, "");
        h.ei_hear(&mut peer);
        let device = resumed::<reis::ei::Pointer>(&peer);
        device.device().start_emulating(0, 0);
        (peer, device)
    }

    fn move_by(
        h: &mut crate::harness::Harness,
        peer: &crate::harness::EiPeer,
        device: &reis::event::Device,
        (dx, dy): (f32, f32),
    ) {
        let pointer = device.interface::<reis::ei::Pointer>().unwrap();
        pointer.motion_relative(dx, dy);
        device.device().frame(0, 0);
        let _ = peer.context.flush();
        h.run_for(5);
    }

    fn click(
        h: &mut crate::harness::Harness,
        peer: &crate::harness::EiPeer,
        device: &reis::event::Device,
    ) {
        let button = device.interface::<reis::ei::Button>().unwrap();
        for state in [
            reis::ei::button::ButtonState::Press,
            reis::ei::button::ButtonState::Released,
        ] {
            button.button(0x110, state);
            device.device().frame(0, 0);
        }
        let _ = peer.context.flush();
        h.run_for(5);
    }

    #[test]
    fn a_click_right_after_an_app_moved_the_pointer_on_a_prompt_answers_nothing() {
        use crate::harness::{LEFT, clock::advance};
        use reprisekit::controls::form::CONSENT_ARM;
        for (what, from, jitter) in [
            ("onto it", None, false),
            ("onto it, and the mouse jittered", None, true),
            ("from one button of it to another", Some(-60.0), false),
        ] {
            let mut h = crate::harness::Harness::new();
            let ((mut p, prompt), _app) = crate::consent::tests::prompt_and_window(&mut h);
            let on = crate::consent::tests::middle(&h, &prompt);
            let (peer, device) = app_pointer(&mut h);
            let start = from.map_or((5.0, 5.0), |dx| (on.x + dx, on.y));
            h.pointer_to(start.0, start.1);
            advance(CONSENT_ARM);
            let by = ((on.x - start.0) as f32, (on.y - start.1) as f32);
            move_by(&mut h, &peer, &device, by);
            assert_eq!(h.state.pointer_location(), on, "{what}");
            if jitter {
                h.pointer_to(on.x + 1.0, on.y);
            }
            for heard in [0, 2] {
                h.button(LEFT, true);
                h.button(LEFT, false);
                h.roundtrip(&mut p);
                assert_eq!(p.side.buttons.len(), heard, "{what}");
                advance(CONSENT_ARM * 2);
            }
        }
    }

    #[test]
    fn senders_revoked_mid_click_leave_their_source_no_press_held() {
        use reis::ei::button::ButtonState;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "org.example.Editor", 300, 150);
        let r = h.state.win(t.id).unwrap().frame_rect();
        h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        let press = |h: &mut crate::harness::Harness,
                     peer: &crate::harness::EiPeer,
                     device: &reis::event::Device,
                     code: u32,
                     states: &[ButtonState]| {
            let button = device.interface::<reis::ei::Button>().unwrap();
            for &state in states {
                button.button(code, state);
                device.device().frame(0, 0);
            }
            let _ = peer.context.flush();
            h.run_for(5);
        };
        let (peer, device) = app_pointer(&mut h);
        // The device starting to emulate is activity; it comes before the dark.
        press(&mut h, &peer, &device, 0x110, &[]);
        crate::idle::screen_off(&mut h.state);
        press(&mut h, &peer, &device, 0x110, &[ButtonState::Press]);
        h.state.eis_revoke_senders();
        drop(peer);
        let (peer, device) = app_pointer(&mut h);
        let click = [ButtonState::Press, ButtonState::Released];
        press(&mut h, &peer, &device, 0x111, &click);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.buttons,
            [(0x111, true), (0x111, false)],
            "only the next sender's click"
        );
    }

    #[test]
    fn a_nan_motion_leaves_the_pointer_where_it_was() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let (peer, device) = app_pointer(&mut h);
        move_by(&mut h, &peer, &device, (10.0, 10.0));
        let before = h.state.pointer_location();
        move_by(&mut h, &peer, &device, (f32::NAN, 0.0));
        move_by(&mut h, &peer, &device, (f32::INFINITY, 0.0));
        assert_eq!(h.state.pointer_location(), before);
        move_by(&mut h, &peer, &device, (5.0, 0.0));
        assert_eq!(
            h.state.pointer_location(),
            before + Point::<f64, Logical>::from((5.0, 0.0)),
            "motion goes on"
        );
    }

    #[test]
    fn an_apps_text_does_not_reach_the_locker_holding_the_lock() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let (_lock, _surface) = h.map_lock_surface(&mut c);
        let (peer, keyboard) = sender_keyboard(&mut h);
        h.roundtrip(&mut c);
        c.side.keys.clear();
        send_keysym(&mut h, &peer, &keyboard, 'a' as u32);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [], "the locker hears nothing");
    }

    #[test]
    fn under_the_lock_an_apps_pointer_and_keys_do_nothing() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let (_lock, _surface) = h.map_lock_surface(&mut c);
        let (peer, device) = app_pointer(&mut h);
        let keys = h.state.keys_create(Some(String::new()));
        h.roundtrip(&mut c);
        c.side.keys.clear();
        c.side.buttons.clear();
        let before = h.state.pointer_location();
        move_by(&mut h, &peer, &device, (40.0, 30.0));
        click(&mut h, &peer, &device);
        h.state.keys_key(keys, 30, true);
        h.state.keys_key(keys, 30, false);
        h.state.keys_pointer(keys, Pointer::Motion(40.0, 30.0));
        h.state.keys_pointer(keys, Pointer::Button(0x110, true));
        h.state.keys_pointer(keys, Pointer::Button(0x110, false));
        h.roundtrip(&mut c);
        assert_eq!(h.state.pointer_location(), before, "the pointer stays");
        assert_eq!(c.side.buttons, [], "no click reaches the lock");
        assert_eq!(c.side.keys, [], "no key reaches the lock");
    }

    fn send_key(
        h: &mut crate::harness::Harness,
        peer: &crate::harness::EiPeer,
        device: &reis::event::Device,
        code: u32,
        pressed: bool,
    ) {
        let keyboard = (device.interface::<reis::ei::Keyboard>()).expect("the device has keys");
        device.device().start_emulating(0, 0);
        let state = match pressed {
            true => reis::ei::keyboard::KeyState::Press,
            false => reis::ei::keyboard::KeyState::Released,
        };
        keyboard.key(code, state);
        device.device().frame(0, 0);
        let _ = peer.context.flush();
        h.run_for(5);
    }

    #[test]
    fn an_apps_power_and_sleep_keys_run_no_power_action() {
        const POWER: u32 = 116;
        const SLEEP: u32 = 142;
        let mut config = crate::config::Config::default();
        config.power.power_button = crate::config::PowerAction::Ask;
        config.power.sleep_button = crate::config::PowerAction::Ask;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let keys = h.state.keys_create(Some(String::new()));
        let (peer, keyboard) = sender_keyboard(&mut h);
        for code in [POWER, SLEEP] {
            h.state.keys_key(keys, code, true);
            h.state.keys_key(keys, code, false);
            send_key(&mut h, &peer, &keyboard, code, true);
            send_key(&mut h, &peer, &keyboard, code, false);
            assert!(
                h.state.active_dialog_id().is_none(),
                "key {code} asks nothing"
            );
        }
        let server = h.state.keys_create(None);
        h.state.keys_key(server, SLEEP, true);
        h.state.keys_key(server, SLEEP, false);
        assert!(
            h.state.active_dialog_id().is_some(),
            "the remote desktop server's keys ask"
        );
    }

    #[test]
    fn a_remote_senders_power_key_turns_the_screens_off_until_its_next_press() {
        use reis::ei::{Keyboard, keyboard::KeyState};
        const POWER: u32 = 116;
        let mut config = crate::config::Config::default();
        config.power.power_button = crate::config::PowerAction::ScreenOff;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut peer = h.ei_remote_session();
        h.ei_hear(&mut peer);
        let device = (peer.heard.iter())
            .find_map(|e| {
                match e {
                    reis::event::EiEvent::DeviceResumed(r) => Some(r.device.clone()),
                    _ => None,
                }
                .filter(|d| d.interface::<Keyboard>().is_some())
            })
            .expect("the keyboard is resumed");
        device.device().start_emulating(0, 0);
        for (state, off) in [
            (KeyState::Press, true),
            (KeyState::Released, true),
            (KeyState::Press, false),
            (KeyState::Released, false),
        ] {
            device.interface::<Keyboard>().unwrap().key(POWER, state);
            device.device().frame(0, 0);
            let _ = peer.context.flush();
            h.run_for(5);
            assert_eq!(h.state.idle.steps.screen_off, off, "{state:?}");
        }
    }

    #[test]
    fn an_apps_ctrl_alt_f2_reaches_no_window() {
        const CTRL: u32 = 29;
        const ALT: u32 = 56;
        const F2: u32 = 60;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 200, 200);
        h.state.focus_window(t.id);
        let (peer, keyboard) = sender_keyboard(&mut h);
        h.roundtrip(&mut c);
        c.side.keys.clear();
        for (code, pressed) in [(CTRL, true), (ALT, true), (F2, true), (F2, false)] {
            send_key(&mut h, &peer, &keyboard, code, pressed);
        }
        h.roundtrip(&mut c);
        assert!(
            !c.side.keys.iter().any(|k| k.0 == F2),
            "the VT key goes nowhere: {:?}",
            c.side.keys
        );
    }

    #[test]
    fn an_apps_radio_keys_do_nothing() {
        use crate::keys::KEY_XF86Bluetooth;
        const BLUETOOTH: u32 = 237;
        const WLAN: u32 = 238;
        const RFKILL: u32 = 247;
        let mut config = crate::config::Config::default();
        config.keybinds.push(crate::config::Keybind {
            mods: 0,
            trigger: crate::config::Trigger::Key(KEY_XF86Bluetooth),
            action: crate::config::Action::Wifi,
        });
        config.keybinds.push(crate::config::Keybind {
            mods: 0,
            trigger: crate::config::Trigger::Key(crate::keyroute::KEY_XF86RFKILL),
            action: crate::config::Action::Wifi,
        });
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let jobs = h.state.key_input.media.capture();
        let keys = h.state.keys_create(Some(String::new()));
        let (peer, keyboard) = sender_keyboard(&mut h);
        for code in [BLUETOOTH, WLAN, RFKILL] {
            h.state.keys_key(keys, code, true);
            h.state.keys_key(keys, code, false);
            send_key(&mut h, &peer, &keyboard, code, true);
            send_key(&mut h, &peer, &keyboard, code, false);
        }
        assert_eq!(jobs.try_iter().count(), 0, "no radio turns");
        for code in [BLUETOOTH, WLAN, RFKILL] {
            h.key(code, true);
            h.key(code, false);
        }
        let wifi = jobs.try_iter().filter(|j| *j == crate::media::Job::Wifi);
        assert_eq!(wifi.count(), 3, "the computer's own keys turn them");
    }

    #[test]
    fn a_key_an_app_holds_into_the_lock_is_released() {
        const SHIFT: u32 = 42;
        const CTRL: u32 = 29;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let (peer, keyboard) = sender_keyboard(&mut h);
        let keys = h.state.keys_create(Some(String::new()));
        send_key(&mut h, &peer, &keyboard, SHIFT, true);
        h.state.keys_key(keys, CTRL, true);
        let mods = |h: &crate::harness::Harness| {
            let m = h.state.seat.get_keyboard().unwrap().modifier_state();
            (m.shift, m.ctrl)
        };
        assert_eq!(mods(&h), (true, true), "both held");
        crate::lockview::engage(&mut h.state);
        assert_eq!(mods(&h), (false, false), "the lock lets both go");
        send_key(&mut h, &peer, &keyboard, SHIFT, false);
        h.state.keys_key(keys, CTRL, false);
        assert_eq!(mods(&h), (false, false));
    }

    #[test]
    fn a_remote_release_under_the_lock_leaves_the_seat_alone() {
        const SHIFT: u32 = 42;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.idle.screen_off_after = 60;
        let keys = h.state.keys_create(Some(String::new()));
        crate::lockview::engage(&mut h.state);
        h.key(SHIFT, true);
        let shift = |h: &crate::harness::Harness| {
            h.state.seat.get_keyboard().unwrap().modifier_state().shift
        };
        assert!(shift(&h), "the seat's Shift is down");
        crate::idle::idle_for(&mut h.state, std::time::Duration::from_secs(59));
        assert!(!h.state.idle.steps.screen_off);
        h.state.keys_key(keys, SHIFT, false);
        assert!(shift(&h), "the seat's Shift stays down");
        crate::idle::idle_for(&mut h.state, std::time::Duration::from_secs(2));
        assert!(h.state.idle.steps.screen_off, "the release is no activity");
        h.key(SHIFT, false);
    }

    #[test]
    fn a_sender_does_not_let_go_of_a_key_it_does_not_hold() {
        const SHIFT: u32 = 42;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let (peer, keyboard) = sender_keyboard(&mut h);
        h.key(SHIFT, true);
        send_key(&mut h, &peer, &keyboard, SHIFT, false);
        let shift = h.state.seat.get_keyboard().unwrap().modifier_state().shift;
        assert!(shift, "the seat's Shift stays down");
        h.key(SHIFT, false);
    }

    #[test]
    fn a_key_a_sender_holds_is_released_when_its_devices_are_made_again() {
        const SHIFT: u32 = 42;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let (peer, keyboard) = sender_keyboard(&mut h);
        send_key(&mut h, &peer, &keyboard, SHIFT, true);
        let shift = |h: &crate::harness::Harness| {
            h.state.seat.get_keyboard().unwrap().modifier_state().shift
        };
        assert!(shift(&h), "held");
        h.state.eis_readvertise();
        assert!(!shift(&h), "let go with the old keyboard");
    }

    #[test]
    fn only_the_remote_desktop_servers_sender_is_remote_control() {
        let mut h = crate::harness::Harness::new();
        let plain = h.ei_keyboard(Kind::Sender);
        assert!(
            !h.state.remote_controlled(),
            "a plain sender, as Deskflow's, does not count"
        );
        let remote = h.ei_remote_session();
        assert!(h.state.remote_controlled());
        h.ei_close(remote);
        assert!(
            !h.state.remote_controlled(),
            "the plain sender still connected does not count"
        );
        h.ei_close(plain);
    }

    #[test]
    fn an_input_capture_receiver_is_not_remote_control() {
        let mut h = crate::harness::Harness::new();
        let _peer = h.ei_keyboard(Kind::Receiver);
        assert!(!h.state.remote_controlled());
    }

    /// Flushes `peer` and turns the loop until the compositor lets it go, at most `ms` of the
    /// test clock; calls `each` once per turn.
    fn turn_until_gone(
        h: &mut crate::harness::Harness,
        peer: &crate::harness::EiPeer,
        ms: u64,
        mut each: impl FnMut(&crate::harness::Harness),
    ) -> bool {
        for _ in 0..ms / 5 {
            let _ = peer.context.flush();
            h.run_for(5);
            each(h);
            if h.state.inputproto.eis.get(peer.id).is_none() {
                return true;
            }
        }
        false
    }

    #[test]
    fn a_bind_flood_disconnects_the_client() {
        let mut h = crate::harness::Harness::new();
        let mut peer = h.ei_keyboard(Kind::Receiver);
        h.ei_hear(&mut peer);
        let seat = resumed::<reis::ei::Keyboard>(&peer).seat().clone();
        let keyboard = allowed_caps(crate::inputproto::DEVICE_KEYBOARD);
        for i in 0..2000 {
            seat.bind_capabilities(if i % 2 == 0 {
                BitFlags::empty()
            } else {
                keyboard
            });
        }
        let keymap = std::fs::File::from(
            (h.state.inputproto.eis.keymap.as_ref())
                .expect("the keyboard's keymap")
                .0
                .try_clone()
                .unwrap(),
        );
        use std::os::unix::fs::MetadataExt;
        let file = |m: &std::fs::Metadata| (m.dev(), m.ino());
        let ours = file(&keymap.metadata().unwrap());
        let copies = || {
            std::fs::read_dir("/proc/self/fd")
                .unwrap()
                .filter_map(|e| std::fs::metadata(e.ok()?.path()).ok())
                .filter(|m| file(m) == ours)
                .count()
        };
        let before = copies();
        let mut most = before;
        let gone = turn_until_gone(&mut h, &peer, 20_000, |_| most = most.max(copies()));
        assert!(gone, "a client that binds and never reads is let go");
        assert!(
            most <= before + 2,
            "the keymap is held at most twice more meanwhile, held {} more",
            most - before
        );
    }

    #[test]
    fn a_client_rebinding_fast_waits_between_binds() {
        let mut h = crate::harness::Harness::new();
        let mut peer = h.ei_keyboard(Kind::Receiver);
        h.ei_hear(&mut peer);
        let seat = resumed::<reis::ei::Keyboard>(&peer).seat().clone();
        let keyboard = allowed_caps(crate::inputproto::DEVICE_KEYBOARD);
        for i in 0..200 {
            seat.bind_capabilities(if i % 2 == 0 {
                BitFlags::empty()
            } else {
                keyboard
            });
        }
        peer.heard.clear();
        for _ in 0..40 {
            let _ = peer.context.flush();
            h.ei_hear(&mut peer);
        }
        let added = (peer.heard.iter())
            .filter(|e| matches!(e, reis::event::EiEvent::DeviceAdded(_)))
            .count();
        assert!(
            (1..=10).contains(&added),
            "a few keyboards in 200 ms, got {added}"
        );
    }

    #[test]
    fn unframed_requests_disconnect_the_client() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let (peer, device) = app_pointer(&mut h);
        let pointer = device.interface::<reis::ei::Pointer>().unwrap();
        for _ in 0..5000 {
            pointer.motion_relative(0.0, 0.0);
            device.device().frame(0, 0);
        }
        let gone = turn_until_gone(&mut h, &peer, 500, |_| {});
        assert!(!gone, "framed motion keeps the client");
        for _ in 0..5000 {
            pointer.motion_relative(0.0, 0.0);
        }
        let gone = turn_until_gone(&mut h, &peer, 5_000, |_| {});
        assert!(gone, "5000 motions never framed drop the client");
    }
}
