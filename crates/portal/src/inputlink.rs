//! The one long-lived Wayland connection behind the portals that need the compositor. Each request
//! goes out on the thread that makes it. A thread of the link's own reads the events, and those of
//! capture, shortcuts and clipboard objects go on into an async channel each owns.

use crate::inputproto::{
    reprise_active_window_v1::{self, RepriseActiveWindowV1},
    reprise_area_pick_v1::{self, RepriseAreaPickV1},
    reprise_color_pick_v1::{self, RepriseColorPickV1},
    reprise_eis_client_v1::RepriseEisClientV1,
    reprise_input_capture_v1::{self, RepriseInputCaptureV1},
    reprise_input_v1::{self, Kind, PromptKind, RepriseInputV1},
    reprise_keys_v1::{KeyState, RepriseKeysV1},
    reprise_lock_screen_v1::{self, Reason, RepriseLockScreenV1},
    reprise_prompt_v1::ReprisePromptV1,
    reprise_sandboxed_v1::{self, RepriseSandboxedV1},
    reprise_shortcuts_v1::{self, RepriseShortcutsV1},
    reprise_x11_export_v1::{self, RepriseX11ExportV1},
};
use crate::stops::{self, Stops};
use reprisebus::inputlimits::{CAPTURES, SHORTCUTS};
use reprisekit::raster::Rect;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use wayland_client::backend::{ObjectId, WaylandError};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_callback::{self, WlCallback},
    wl_output, wl_registry,
    wl_seat::WlSeat,
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Barrier {
    pub id: u32,
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureEvent {
    Activated { activation_id: u32, barrier_id: u32, x: f64, y: f64 },
    Deactivated { activation_id: u32 },
    ZonesChanged,
}

/// A remote client's monitor as `set_layout` takes it: x, y, width, height and scale in percent.
pub type Monitor = (i32, i32, i32, i32, u32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockEvent {
    /// The names of the screens made for lock mode, primary first.
    Screens(Vec<String>),
    Ended(WEnum<Reason>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShortcutEvent {
    Activated { id: String, time: u32 },
    Deactivated { id: String, time: u32 },
    Changed,
}

#[derive(Debug)]
pub enum ClipEvent {
    /// The clipboard has a new copy: the types the session is shown of it, and whether it is the
    /// session's own.
    Owner { mimes: Vec<String>, own: bool },
    /// A program pastes the session's copy as `mime`, reading what is written into `sink`.
    Paste { mime: String, sink: OwnedFd },
}

/// The events a clipboard object queues; past it a paste ends empty.
const CLIP_EVENTS: usize = 64;
/// The types kept of one copy's offer.
const MAX_OFFERED: usize = 256;

/// Whose RemoteDesktop session an input object serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// Reprise's remote desktop server, for the session started without a dialog
    /// (`crate::trusted`).
    Server,
    /// An app, by the app id the frontend gave, "" when it gave none.
    App(String),
}

/// What a prompt asks for and which app asks, as the compositor hears it
/// ([`Link::describe_prompt`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asks {
    /// Remote control or an input capture.
    Control(String),
    /// Any other permission.
    Permission(String),
}

struct Shared {
    zones: Vec<Zone>,
    zone_set: u32,
    /// The compositor's last `reprise_sandboxed_v1` list; None before the first.
    sandboxed: Option<BTreeSet<String>>,
    /// The recorders the compositor started for the user (`recorder_granted`).
    grants: crate::trusted::Grants,
    /// Each lock-screen object's screens at its last `done`, until it ends or goes.
    lock_screens: HashMap<ObjectId, Vec<String>>,
}

/// The thread and the connection end with the last clone.
#[derive(Clone)]
pub struct Link(Arc<Connected>);

impl std::ops::Deref for Link {
    type Target = Connected;

    fn deref(&self) -> &Connected {
        &self.0
    }
}

pub struct Connected {
    conn: Connection,
    qh: QueueHandle<State>,
    input: RepriseInputV1,
    /// None when the compositor offers no data control.
    data_control: Option<(ExtDataControlManagerV1, WlSeat)>,
    wake: UnixStream,
    shared: Arc<Mutex<Shared>>,
    live_captures: AtomicUsize,
    live_shortcuts: AtomicUsize,
    sandboxed_changes: async_channel::Receiver<()>,
    app_stops: async_channel::Receiver<String>,
    stops: Stops,
}

/// One NotifyPointer call as a `reprise_keys_v1` request; distances are logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Pointer {
    Motion(f64, f64),
    /// To (x, y) of the named output, in its logical coordinates.
    MotionAbsolute(String, f64, f64),
    /// An evdev button, pressed or released.
    Button(u32, bool),
    Axis(f64, f64),
    /// Wheel notches on the vertical axis, else the horizontal one.
    Wheel {
        vertical: bool,
        steps: i32,
    },
}

/// Dropping it destroys the `reprise_eis_client_v1`, disconnecting the libei client.
pub struct EisHandle {
    link: Link,
    object: RepriseEisClientV1,
}

impl EisHandle {
    /// Whether the session may answer permission prompts, off until asked for. Sent only to a v18
    /// compositor; an older one lets no session.
    pub fn answer_prompts(&self, allow: bool) {
        if self.link.has_prompts() {
            self.object.answer_prompts(allow.into());
            self.link.flush();
        }
    }
}

impl Drop for EisHandle {
    fn drop(&mut self) {
        self.object.destroy();
        self.link.flush();
    }
}

/// Dropping it destroys the `reprise_input_capture_v1` and every barrier it holds.
pub struct CaptureHandle {
    link: Link,
    object: RepriseInputCaptureV1,
    events: async_channel::Receiver<CaptureEvent>,
}

impl CaptureHandle {
    /// A receiver on `fd` offered only the `devices` (keyboard and pointer bits) the session holds.
    pub fn connect_receiver(&self, fd: OwnedFd, devices: u32) -> EisHandle {
        self.link.connect_eis(fd, Kind::Receiver, Some(&self.object), devices)
    }

    pub fn set_barriers(&self, barriers: &[Barrier]) {
        self.object.clear_barriers();
        for b in barriers {
            self.object.add_barrier(b.id, b.x1, b.y1, b.x2, b.y2);
        }
        self.link.flush();
    }

    pub fn enable(&self) {
        self.object.enable();
        self.link.flush();
    }

    pub fn disable(&self) {
        self.object.disable();
        self.link.flush();
    }

    /// None ends whatever is active: the frontend may call Release with no activation_id.
    pub fn release(&self, activation_id: Option<u32>, pos: Option<(f64, f64)>) {
        let (x, y) = pos.unwrap_or_default();
        self.object.release(activation_id.unwrap_or(0), pos.is_some().into(), x, y);
        self.link.flush();
    }

    pub fn events(&self) -> async_channel::Receiver<CaptureEvent> {
        self.events.clone()
    }
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        self.object.destroy();
        self.link.flush();
        self.events.close();
        self.link.live_captures.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Dropping it destroys the `reprise_shortcuts_v1`; the compositor lets go of the app's chords once
/// no object for that app is left.
pub struct ShortcutsHandle {
    link: Link,
    object: RepriseShortcutsV1,
    events: async_channel::Receiver<ShortcutEvent>,
}

impl ShortcutsHandle {
    pub fn events(&self) -> async_channel::Receiver<ShortcutEvent> {
        self.events.clone()
    }
}

impl Drop for ShortcutsHandle {
    fn drop(&mut self) {
        // Destroyed ahead of any later create, so the place is free by the time it is reused.
        self.object.destroy();
        self.link.flush();
        self.events.close();
        self.link.live_shortcuts.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One session's keys. Dropping it destroys the `reprise_keys_v1`, releasing every key it holds.
pub struct KeysHandle {
    link: Link,
    object: RepriseKeysV1,
}

impl KeysHandle {
    pub fn key(&self, code: u32, pressed: bool) {
        self.object.key(code, key_state(pressed));
        self.link.flush();
    }

    pub fn keysym(&self, sym: u32, pressed: bool) {
        self.object.keysym(sym, key_state(pressed));
        self.link.flush();
    }

    pub fn pointer(&self, input: Pointer) {
        send_pointer(&self.object, input);
        self.link.flush();
    }

    /// As [`EisHandle::answer_prompts`].
    pub fn answer_prompts(&self, allow: bool) {
        if self.link.has_prompts() {
            self.object.answer_prompts(allow.into());
            self.link.flush();
        }
    }
}

impl Drop for KeysHandle {
    fn drop(&mut self) {
        self.object.destroy();
        self.link.flush();
    }
}

/// What the compositor knows of one prompt. Dropping it leaves the prompt undescribed.
pub struct PromptHandle {
    link: Link,
    object: ReprisePromptV1,
}

impl Drop for PromptHandle {
    fn drop(&mut self) {
        self.object.destroy();
        self.link.flush();
    }
}

/// One question to the compositor: a colour pick, an area pick, the active window or an X11
/// window's export. Dropping it destroys its object, closing a picker that is still open or
/// revoking the export.
pub struct PickHandle<T> {
    link: Link,
    destroy: Box<dyn Fn() + Send + Sync>,
    answer: async_channel::Receiver<Option<T>>,
}

impl<T> PickHandle<T> {
    /// The answer, None for a cancel. A lost link gives none: it ends the process.
    pub async fn answer(&self) -> Option<T> {
        self.answer.recv().await.ok().flatten()
    }
}

impl<T> Drop for PickHandle<T> {
    fn drop(&mut self) {
        (self.destroy)();
        self.link.flush();
    }
}

/// One session's hold on lock mode. Dropping it destroys the `reprise_lock_screen_v1`; lock mode
/// ends once no session holds one.
pub struct LockScreenHandle {
    link: Link,
    object: RepriseLockScreenV1,
    events: async_channel::Receiver<LockEvent>,
    ended: Arc<AtomicBool>,
}

impl LockScreenHandle {
    /// Whether the compositor ended lock mode for it.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    pub fn set_layout(&self, layout: &[Monitor]) {
        self.object.set_layout(layout_bytes(layout));
        self.link.flush();
    }

    /// Name the clients' IP addresses for the console's lock; nothing before v16.
    pub fn set_clients(&self, clients: &[std::net::IpAddr]) {
        if self.object.version() >= 16 {
            let list: Vec<String> = clients.iter().map(ToString::to_string).collect();
            self.object.set_clients(list.join(" "));
            self.link.flush();
        }
    }

    /// Closed once the object is gone: after `ended`, or with the handle.
    pub fn events(&self) -> async_channel::Receiver<LockEvent> {
        self.events.clone()
    }
}

impl Drop for LockScreenHandle {
    fn drop(&mut self) {
        // Destroyed under the lock, so a `done` read meanwhile lists no screens after this.
        let mut shared = self.link.shared.lock().unwrap();
        shared.lock_screens.remove(&self.object.id());
        self.object.destroy();
        drop(shared);
        self.events.close();
        self.link.flush();
    }
}

/// One session's hold on the clipboard: an `ext_data_control_device_v1` of its own. Dropping it
/// destroys the device and the session's copy with it.
pub struct ClipboardHandle {
    link: Link,
    manager: ExtDataControlManagerV1,
    device: ExtDataControlDeviceV1,
    clip: Arc<Mutex<Clip>>,
    events: async_channel::Receiver<ClipEvent>,
}

impl ClipboardHandle {
    pub fn offer(&self, mimes: Vec<String>) {
        // Held until the echo is listed: its event may be read as soon as the request is out.
        let mut clip = self.clip.lock().unwrap();
        if clip.events.is_closed() {
            return;
        }
        let source = self.manager.create_data_source(&self.link.qh, self.clip.clone());
        let mut echo = mimes.clone();
        echo.sort();
        for m in mimes {
            source.offer(m);
        }
        self.device.set_selection(Some(&source));
        clip.echoes.push_back(echo);
        if let Some(old) = clip.source.replace(source) {
            old.destroy();
        }
        if let Some(offer) = clip.offer.take() {
            offer.destroy();
        }
        drop(clip);
        self.link.flush();
    }

    /// Have the clipboard's copy written into `sink` as `mime`; `sink` closes unwritten when the
    /// copy is gone or shows the session no `mime`.
    pub fn receive(&self, mime: String, sink: OwnedFd) {
        let clip = self.clip.lock().unwrap();
        if let Some(offer) = clip.offer.as_ref().filter(|o| shown(o).contains(&mime)) {
            offer.receive(mime, sink.as_fd());
            self.link.flush();
        }
    }

    /// Closed once the object is gone.
    pub fn events(&self) -> async_channel::Receiver<ClipEvent> {
        self.events.clone()
    }
}

impl Drop for ClipboardHandle {
    fn drop(&mut self) {
        self.clip.lock().unwrap().end();
        self.device.destroy();
        self.link.flush();
    }
}

/// `set_layout`'s array: each monitor's five words in native byte order.
fn layout_bytes(layout: &[Monitor]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(layout.len() * 20);
    for &(x, y, w, h, scale) in layout {
        for word in [x, y, w, h] {
            bytes.extend(word.to_ne_bytes());
        }
        bytes.extend(scale.to_ne_bytes());
    }
    bytes
}

impl Link {
    pub fn start() -> Result<Link, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("wayland: {e}"))?;
        Link::start_on(conn, true)
    }

    /// With `exit_when_lost`, the end of the connection ends the process, and the Stops outlive it.
    fn start_on(conn: Connection, exit_when_lost: bool) -> Result<Link, String> {
        let (globals, mut queue) =
            registry_queue_init::<State>(&conn).map_err(|e| format!("registry: {e}"))?;
        let qh = queue.handle();
        let input: RepriseInputV1 =
            globals.bind(&qh, 15..=18, ()).map_err(|e| format!("reprise_input_v1 v15: {e}"))?;
        let xdg: ZxdgOutputManagerV1 =
            globals.bind(&qh, 3..=3, ()).map_err(|e| format!("xdg_output: {e}"))?;
        let data_control = (globals.bind::<ExtDataControlManagerV1, _, _>(&qh, 1..=1, ()).ok())
            .zip(globals.bind::<WlSeat, _, _>(&qh, 1..=1, ()).ok());
        let shared = Arc::new(Mutex::new(Shared {
            zones: Vec::new(),
            zone_set: 1,
            sandboxed: None,
            grants: Default::default(),
            lock_screens: HashMap::new(),
        }));
        input.watch_sandboxed(&qh, ());
        let (changed_tx, changed_rx) = async_channel::bounded(1);
        let (stops_tx, stops_rx) = async_channel::unbounded();
        let stops = match exit_when_lost {
            true => Stops::kept(),
            false => Stops::default(),
        };
        let mut state = State {
            xdg,
            outputs: Vec::new(),
            sandboxed_pending: BTreeSet::new(),
            sandboxed_changed: changed_tx,
            app_stopped: stops_tx,
            stops: stops.clone(),
            shared: shared.clone(),
            registry: globals.registry().clone(),
        };
        for g in globals
            .contents()
            .clone_list()
            .iter()
            .filter(|g| g.interface == wl_output::WlOutput::interface().name)
        {
            state.bind_output(&qh, g.name, g.version.min(4));
        }
        queue.roundtrip(&mut state).map_err(|e| format!("roundtrip: {e}"))?;
        state.publish_zones();
        let (r, w) = wake_pair().map_err(|e| format!("wake socket: {e}"))?;
        let link = Link(Arc::new(Connected {
            conn,
            qh,
            input,
            data_control,
            wake: w,
            shared,
            live_captures: AtomicUsize::new(0),
            live_shortcuts: AtomicUsize::new(0),
            sandboxed_changes: changed_rx,
            app_stops: stops_rx,
            stops,
        }));
        std::thread::Builder::new()
            .name("reprise-portal-input".into())
            .spawn(move || {
                run(queue, state, r);
                if exit_when_lost {
                    // Its unit restarts a portal that ends with a failure.
                    std::process::exit(match crate::owner::compositor() {
                        Ok(_) => {
                            log::error!("connection lost; exiting for a restart");
                            1
                        }
                        Err(e) => {
                            log::info!("the session is over: {e}");
                            0
                        }
                    });
                }
            })
            .map_err(|e| format!("thread: {e}"))?;
        Ok(link)
    }

    /// The Flatpak app ids of the sandboxed clients with a window, None before the first list.
    pub fn sandboxed(&self) -> Option<BTreeSet<String>> {
        self.shared.lock().unwrap().sandboxed.clone()
    }

    /// Use up the compositor's grant for recorder `pid`, if a fresh one is there.
    pub fn take_recorder_grant(&self, pid: u32) -> bool {
        let now = std::time::Instant::now();
        self.shared.lock().unwrap().grants.take(pid, now)
    }

    /// Wakes after each list `sandboxed` takes; several lists may share one wake.
    pub fn sandboxed_changes(&self) -> async_channel::Receiver<()> {
        self.sandboxed_changes.clone()
    }

    /// Whether [`Link::app_stops`] hears the user's Stop now.
    pub fn tells_stops(&self) -> bool {
        self.input.version() >= 17
    }

    /// The app ids the user stopped sharing with in the compositor's menu, for one listener.
    pub fn app_stops(&self) -> async_channel::Receiver<String> {
        self.app_stops.clone()
    }

    pub fn stops(&self) -> &Stops {
        &self.stops
    }

    /// Wait until every Stop the person made before now is in [`Link::stops`]; false when the
    /// connection was lost first. An app can see its share end before the portal hears why.
    pub async fn stops_heard(&self) -> bool {
        if !self.tells_stops() {
            return true;
        }
        let (tx, rx) = async_channel::bounded(1);
        self.conn.display().sync(&self.qh, tx);
        self.flush();
        rx.recv().await.is_ok()
    }

    /// Whether `app`'s start from a remembered permission of `kind` asks.
    pub async fn asks_again(&self, kind: stops::Kind, app: &str) -> bool {
        !self.stops_heard().await || self.stops.asks(kind, app)
    }

    /// The screens the compositor made for the remote client while this portal holds lock mode;
    /// None outside it.
    pub fn lock_mode_screens(&self) -> Option<Vec<String>> {
        let s = self.shared.lock().unwrap();
        s.lock_screens.values().find(|v| !v.is_empty()).cloned()
    }

    pub fn zones(&self) -> (Vec<Zone>, u32) {
        let s = self.shared.lock().unwrap();
        (s.zones.clone(), s.zone_set)
    }

    /// A sender gets the devices in the `reprise_input_v1` mask `devices` and no others; the
    /// server's is counted as a user at the computer, an app's shows the sharing indicator.
    pub fn connect_sender(&self, fd: OwnedFd, devices: u32, owner: Owner) -> EisHandle {
        match owner {
            Owner::Server => self.connect_eis(fd, Kind::RemoteSession, None, devices),
            Owner::App(app) => {
                let object = self.input.connect_app_sender(fd.as_fd(), devices, app, &self.qh, ());
                self.flush();
                EisHandle { link: self.clone(), object }
            }
        }
    }

    fn connect_eis(
        &self,
        fd: OwnedFd,
        kind: Kind,
        capture: Option<&RepriseInputCaptureV1>,
        devices: u32,
    ) -> EisHandle {
        let object = self.input.connect_eis(fd.as_fd(), kind, capture, devices, &self.qh, ());
        self.flush();
        EisHandle { link: self.clone(), object }
    }

    /// A capture object, or None while [`CAPTURES`] are live.
    pub fn create_capture(&self) -> Option<CaptureHandle> {
        self.live_captures
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < CAPTURES).then_some(n + 1))
            .ok()?;
        let (tx, events) = async_channel::unbounded();
        let object = self.input.create_capture(&self.qh, tx);
        self.flush();
        Some(CaptureHandle { link: self.clone(), object, events })
    }

    /// Whether [`Link::create_capture`] gives none now.
    pub fn captures_full(&self) -> bool {
        self.live_captures.load(Ordering::SeqCst) >= CAPTURES
    }

    /// A shortcuts object for `app_id`, or None while [`SHORTCUTS`] are live.
    pub fn create_shortcuts(&self, app_id: &str) -> Option<ShortcutsHandle> {
        self.live_shortcuts
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < SHORTCUTS).then_some(n + 1))
            .ok()?;
        let (tx, events) = async_channel::unbounded();
        let object = self.input.create_shortcuts(app_id.to_string(), &self.qh, tx);
        self.flush();
        Some(ShortcutsHandle { link: self.clone(), object, events })
    }

    pub fn create_keys(&self, owner: Owner) -> KeysHandle {
        let object = match owner {
            Owner::App(app) => self.input.create_app_keys(app, &self.qh, ()),
            Owner::Server => self.input.create_keys(&self.qh, ()),
        };
        self.flush();
        KeysHandle { link: self.clone(), object }
    }

    /// Whether a session can be let answer permission prompts.
    pub fn has_prompts(&self) -> bool {
        self.input.version() >= 18
    }

    /// Say what the prompt windows of process `pid` ask, until the handle goes. Without it, for
    /// [`Asks::Control`] and for an app id of "", only the person answers them. None before v18.
    pub fn describe_prompt(&self, pid: u32, asks: Asks) -> Option<PromptHandle> {
        let (kind, app) = match asks {
            Asks::Control(app) => (PromptKind::Control, app),
            Asks::Permission(app) => (PromptKind::Permission, app),
        };
        self.has_prompts().then(|| {
            let object = self.input.describe_prompt(pid, kind, app, &self.qh, ());
            self.flush();
            PromptHandle { link: self.clone(), object }
        })
    }

    /// Open the compositor's colour picker for the app `app_id`; the pick is 0xRRGGBB.
    pub fn pick_color(&self, app_id: &str) -> PickHandle<u32> {
        let ask = |tx| {
            let object = self.input.pick_color(&self.qh, tx);
            if self.has_prompts() {
                object.asker(app_id.to_string());
            }
            object
        };
        self.ask(ask, RepriseColorPickV1::destroy)
    }

    /// Open the compositor's region select for a screenshot for the app `app_id`, shown as
    /// `name`; the pick is in logical layout coordinates.
    pub fn pick_area(&self, name: &str, app_id: &str) -> PickHandle<Rect> {
        let ask = |tx| {
            let name = repriseapp::wire::text(name).to_string();
            let object = self.input.pick_area(name, &self.qh, tx);
            if self.has_prompts() {
                object.asker(app_id.to_string());
            }
            object
        };
        self.ask(ask, RepriseAreaPickV1::destroy)
    }

    /// The focused window's ext-foreign-toplevel-list identifier; the answer is None with none
    /// focused or the desktop locked.
    pub fn active_window(&self) -> PickHandle<String> {
        self.ask(|tx| self.input.active_window(&self.qh, tx), RepriseActiveWindowV1::destroy)
    }

    /// An xdg-foreign handle for X11 window `xid`, live while the handle lives; the answer is
    /// None unless the window's X client is process `pid`.
    pub fn export_x11(&self, xid: u32, pid: u32) -> PickHandle<String> {
        let ask = |tx| self.input.export_x11_window(xid, pid, &self.qh, tx);
        self.ask(ask, RepriseX11ExportV1::destroy)
    }

    fn ask<T, P: Send + Sync + 'static>(
        &self,
        ask: impl FnOnce(async_channel::Sender<Option<T>>) -> P,
        destroy: fn(&P),
    ) -> PickHandle<T> {
        let (tx, answer) = async_channel::bounded(1);
        let object = ask(tx);
        self.flush();
        PickHandle { link: self.clone(), destroy: Box::new(move || destroy(&object)), answer }
    }

    /// Ask for lock mode with `layout`.
    pub fn lock_screen(&self, layout: &[Monitor]) -> LockScreenHandle {
        let (tx, events) = async_channel::unbounded();
        let ended = Arc::new(AtomicBool::new(false));
        let heard = LockScreen { screens: Mutex::default(), events: tx, ended: ended.clone() };
        let object = self.input.lock_screen(&self.qh, heard);
        object.set_layout(layout_bytes(layout));
        self.flush();
        LockScreenHandle { link: self.clone(), object, events, ended }
    }

    pub fn has_clipboard(&self) -> bool {
        self.data_control.is_some()
    }

    /// A clipboard object of its own; None when the compositor offers no data control.
    pub fn create_clipboard(&self) -> Option<ClipboardHandle> {
        let (manager, seat) = self.data_control.as_ref()?;
        let (tx, events) = async_channel::bounded(CLIP_EVENTS);
        let clip = Clip { offer: None, source: None, echoes: VecDeque::new(), events: tx };
        let clip = Arc::new(Mutex::new(clip));
        let device = manager.get_data_device(seat, &self.qh, clip.clone());
        self.flush();
        Some(ClipboardHandle { link: self.clone(), manager: manager.clone(), device, clip, events })
    }

    /// What a full socket keeps, the thread sends once it drains.
    fn flush(&self) {
        if self.conn.flush().is_err() {
            let _ = (&self.wake).write(&[1]);
        }
    }
}

/// Ours goes to the compositor through the link, the other back to the client from ConnectToEIS.
pub fn socketpair() -> zbus::fdo::Result<(OwnedFd, OwnedFd)> {
    let (ours, theirs) =
        UnixStream::pair().map_err(|e| zbus::fdo::Error::Failed(format!("socketpair: {e}")))?;
    Ok((ours.into(), theirs.into()))
}

/// Both ends non-blocking, so a flood of requests never blocks the sender.
fn wake_pair() -> std::io::Result<(UnixStream, UnixStream)> {
    let (r, w) = UnixStream::pair()?;
    r.set_nonblocking(true)?;
    w.set_nonblocking(true)?;
    Ok((r, w))
}

struct State {
    xdg: ZxdgOutputManagerV1,
    outputs: Vec<(wl_output::WlOutput, ZxdgOutputV1, Zone, bool)>,
    sandboxed_pending: BTreeSet<String>,
    sandboxed_changed: async_channel::Sender<()>,
    app_stopped: async_channel::Sender<String>,
    stops: Stops,
    shared: Arc<Mutex<Shared>>,
    registry: wl_registry::WlRegistry,
}

impl State {
    fn bind_output(&mut self, qh: &QueueHandle<State>, name: u32, version: u32) {
        let out: wl_output::WlOutput = self.registry.bind(name, version, qh, name);
        let xo = self.xdg.get_xdg_output(&out, qh, name);
        self.outputs.push((out, xo, Zone { width: 0, height: 0, x: 0, y: 0 }, false));
    }

    fn publish_zones(&mut self) {
        let zones: Vec<Zone> =
            self.outputs.iter().filter(|o| o.3 && o.2.width > 0).map(|o| o.2.clone()).collect();
        let mut s = self.shared.lock().unwrap();
        if s.zones != zones {
            s.zones = zones;
            // 0 is skipped on wrap, so a client that never called GetZones and sends 0 cannot match.
            s.zone_set = s.zone_set.wrapping_add(1).max(1);
        }
    }
}

/// The types of `offer` a session is shown and may read ([`crate::clipboard::shown`]).
fn shown(offer: &ExtDataControlOfferV1) -> Vec<String> {
    let mimes = offer.data::<Mutex<Vec<String>>>();
    mimes.map_or_else(Vec::new, |m| crate::clipboard::shown(&m.lock().unwrap()))
}

/// The types `offer` offers but Reprise's marks, sorted.
fn offered(offer: &ExtDataControlOfferV1) -> Vec<String> {
    let Some(mimes) = offer.data::<Mutex<Vec<String>>>() else {
        return Vec::new();
    };
    let mimes = mimes.lock().unwrap();
    let mut offered: Vec<String> =
        (mimes.iter()).filter(|m| !crate::clipboard::reprise_mark(m)).cloned().collect();
    offered.sort();
    offered
}

/// What a session's data control device heard: the copy it may read and the one it made.
struct Clip {
    /// The clipboard's copy while it is not the session's and shows the session a type.
    offer: Option<ExtDataControlOfferV1>,
    /// The session's copy while it may be the clipboard's.
    source: Option<ExtDataControlSourceV1>,
    /// The sorted types of each of this device's own `set_selection` requests whose `selection`
    /// event is still to come.
    echoes: VecDeque<Vec<String>>,
    /// Closed once the device is gone.
    events: async_channel::Sender<ClipEvent>,
}

impl Clip {
    fn end(&mut self) {
        if let Some(s) = self.source.take() {
            s.destroy();
        }
        if let Some(o) = self.offer.take() {
            o.destroy();
        }
        self.events.close();
    }

    /// The clipboard has a new copy, `offer`.
    fn selection(&mut self, offer: Option<ExtDataControlOfferV1>) {
        if self.events.is_closed() {
            if let Some(o) = offer {
                o.destroy();
            }
            return;
        }
        if let Some(old) = self.offer.take() {
            old.destroy();
        }
        let mimes = offer.as_ref().map(shown).unwrap_or_default();
        // This device's own `set_selection` requests come back in order, each as one event, with
        // other programs' copies the compositor took in between.
        let own = self.echoes.front() == Some(&offer.as_ref().map(offered).unwrap_or_default());
        if own {
            self.echoes.pop_front();
        } else if self.echoes.is_empty() {
            // The source's `cancelled` may come before or after this, and destroys it then.
            self.source = None;
        }
        match offer {
            Some(o) if !own && !mimes.is_empty() => self.offer = Some(o),
            Some(o) => o.destroy(),
            None => {}
        }
        let _ = self.events.try_send(ClipEvent::Owner { mimes, own });
    }
}

/// What a lock-screen object heard.
struct LockScreen {
    /// Since its last `done`.
    screens: Mutex<Vec<String>>,
    events: async_channel::Sender<LockEvent>,
    ended: Arc<AtomicBool>,
}

fn send_pointer(k: &RepriseKeysV1, input: Pointer) {
    use crate::inputproto::reprise_keys_v1::Axis;
    match input {
        Pointer::Motion(dx, dy) => k.pointer_motion(dx, dy),
        Pointer::MotionAbsolute(output, x, y) => k.pointer_motion_absolute(output, x, y),
        Pointer::Button(button, pressed) => k.pointer_button(button, key_state(pressed)),
        Pointer::Axis(dx, dy) => k.pointer_axis(dx, dy),
        Pointer::Wheel { vertical, steps } => {
            let axis = if vertical { Axis::Vertical } else { Axis::Horizontal };
            k.pointer_axis_discrete(axis, steps);
        }
    }
}

fn key_state(pressed: bool) -> KeyState {
    if pressed { KeyState::Pressed } else { KeyState::Released }
}

fn run(mut queue: wayland_client::EventQueue<State>, mut state: State, wake: UnixStream) {
    loop {
        if let Err(e) = queue.dispatch_pending(&mut state) {
            log::warn!("dispatch: {e}");
            break;
        }
        // A full socket keeps the rest for a later round; the poll below also wakes when it drains.
        let unflushed = match queue.flush() {
            Ok(()) => false,
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => true,
            Err(e) => {
                log::warn!("flush: {e}");
                break;
            }
        };
        // None means events are already queued: dispatch them rather than block in poll.
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let mut fds = [
            libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: if unflushed { libc::POLLIN | libc::POLLOUT } else { libc::POLLIN },
                revents: 0,
            },
            libc::pollfd { fd: wake.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: `fds` holds the two pollfds the count names, and both fds stay open for the call: the
        // guard holds the connection's, `wake` is owned here.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if n < 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            break;
        }
        if fds[1].revents & libc::POLLIN != 0 {
            let mut buf = [0u8; 64];
            while let Ok(n) = (&wake).read(&mut buf) {
                if n == 0 {
                    // Every Link is gone, so nothing can ask again. The connection closes with them.
                    log::info!("last handle dropped, closing the connection");
                    return;
                }
            }
        }
        // A hangup or error with nothing left to read: poll would return on it at once, forever.
        let gone = fds[0].revents & (libc::POLLHUP | libc::POLLERR) != 0;
        if gone && fds[0].revents & libc::POLLIN == 0 {
            log::warn!("poll revents {:#x}", fds[0].revents);
            break;
        }
        if fds[0].revents & libc::POLLIN != 0 {
            // EAGAIN is not a lost connection: the socket may be empty by the time we read.
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(e) => {
                    log::warn!("read: {e}");
                    break;
                }
            }
        } else {
            drop(guard);
        }
    }
    log::warn!("connection lost");
}

impl Dispatch<RepriseInputV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &RepriseInputV1,
        event: reprise_input_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            reprise_input_v1::Event::RecorderGranted { pid } => {
                log::info!("the compositor started recorder {pid} for the user");
                let now = std::time::Instant::now();
                state.shared.lock().unwrap().grants.grant(pid, now);
            }
            reprise_input_v1::Event::AppStopped { app_id } => {
                // Here and not at the channel's end, so [`Link::stops_heard`] finds it.
                state.stops.stop(&app_id);
                let _ = state.app_stopped.try_send(app_id);
            }
        }
    }
}

impl Dispatch<WlCallback, async_channel::Sender<()>> for State {
    fn event(
        _: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        heard: &async_channel::Sender<()>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            let _ = heard.try_send(());
        }
    }
}
delegate_noop!(State: ignore RepriseEisClientV1);
delegate_noop!(State: ignore RepriseKeysV1);
delegate_noop!(State: ignore ReprisePromptV1);
delegate_noop!(State: ignore ZxdgOutputManagerV1);
delegate_noop!(State: ignore ExtDataControlManagerV1);
delegate_noop!(State: ignore WlSeat);

impl Dispatch<ExtDataControlDeviceV1, Arc<Mutex<Clip>>> for State {
    fn event(
        _: &mut Self,
        device: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        clip: &Arc<Mutex<Clip>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::Selection { id } => {
                clip.lock().unwrap().selection(id)
            }
            ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                offer.destroy();
            }
            ext_data_control_device_v1::Event::Finished => {
                clip.lock().unwrap().end();
                device.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(State, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, Mutex::new(Vec::new())),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, Mutex<Vec<String>>> for State {
    fn event(
        _: &mut Self,
        _: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        mimes: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            let mut mimes = mimes.lock().unwrap();
            if mimes.len() < MAX_OFFERED {
                mimes.push(mime_type);
            }
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, Arc<Mutex<Clip>>> for State {
    fn event(
        _: &mut Self,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        clip: &Arc<Mutex<Clip>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut clip = clip.lock().unwrap();
        let current = clip.source.as_ref() == Some(source);
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } if current => {
                let _ = clip.events.try_send(ClipEvent::Paste { mime: mime_type, sink: fd });
            }
            ext_data_control_source_v1::Event::Cancelled => {
                if current {
                    clip.source = None;
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        ev: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match ev {
            wl_registry::Event::Global { name, interface, version }
                if interface == wl_output::WlOutput::interface().name =>
            {
                state.bind_output(qh, name, version.min(4));
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(i) = state.outputs.iter().position(|o| o.0.data::<u32>() == Some(&name))
                {
                    let (o, xo, _, _) = state.outputs.remove(i);
                    xo.destroy();
                    if o.version() >= 3 {
                        o.release();
                    }
                    state.publish_zones();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        out: &wl_output::WlOutput,
        ev: wl_output::Event,
        _: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Done = ev {
            if let Some(o) = state.outputs.iter_mut().find(|o| &o.0 == out) {
                o.3 = true;
            }
            state.publish_zones();
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for State {
    fn event(
        state: &mut Self,
        xo: &ZxdgOutputV1,
        ev: zxdg_output_v1::Event,
        _: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(o) = state.outputs.iter_mut().find(|o| &o.1 == xo) else {
            return;
        };
        match ev {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                o.2.x = x;
                o.2.y = y;
            }
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                o.2.width = width as u32;
                o.2.height = height as u32;
            }
            _ => {}
        }
    }
}

impl Dispatch<RepriseInputCaptureV1, async_channel::Sender<CaptureEvent>> for State {
    fn event(
        _: &mut Self,
        _: &RepriseInputCaptureV1,
        ev: reprise_input_capture_v1::Event,
        tx: &async_channel::Sender<CaptureEvent>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let e = match ev {
            reprise_input_capture_v1::Event::Activated { activation_id, barrier_id, x, y } => {
                CaptureEvent::Activated { activation_id, barrier_id, x, y }
            }
            reprise_input_capture_v1::Event::Deactivated { activation_id } => {
                CaptureEvent::Deactivated { activation_id }
            }
            reprise_input_capture_v1::Event::ZonesChanged => CaptureEvent::ZonesChanged,
        };
        let _ = tx.try_send(e);
    }
}

impl Dispatch<RepriseColorPickV1, async_channel::Sender<Option<u32>>> for State {
    fn event(
        _: &mut Self,
        _: &RepriseColorPickV1,
        ev: reprise_color_pick_v1::Event,
        tx: &async_channel::Sender<Option<u32>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let _ = tx.try_send(match ev {
            reprise_color_pick_v1::Event::Picked { rgb } => Some(rgb),
            reprise_color_pick_v1::Event::Cancelled => None,
        });
    }
}

impl Dispatch<RepriseAreaPickV1, async_channel::Sender<Option<Rect>>> for State {
    fn event(
        _: &mut Self,
        _: &RepriseAreaPickV1,
        ev: reprise_area_pick_v1::Event,
        tx: &async_channel::Sender<Option<Rect>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let _ = tx.try_send(match ev {
            reprise_area_pick_v1::Event::Picked { x, y, width, height } => {
                Some(Rect::new(x, y, width, height))
            }
            reprise_area_pick_v1::Event::Cancelled => None,
        });
    }
}

impl Dispatch<RepriseActiveWindowV1, async_channel::Sender<Option<String>>> for State {
    fn event(
        _: &mut Self,
        _: &RepriseActiveWindowV1,
        ev: reprise_active_window_v1::Event,
        tx: &async_channel::Sender<Option<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let reprise_active_window_v1::Event::Window { identifier } = ev;
        let _ = tx.try_send(Some(identifier).filter(|i| !i.is_empty()));
    }
}

impl Dispatch<RepriseX11ExportV1, async_channel::Sender<Option<String>>> for State {
    fn event(
        _: &mut Self,
        _: &RepriseX11ExportV1,
        ev: reprise_x11_export_v1::Event,
        tx: &async_channel::Sender<Option<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let reprise_x11_export_v1::Event::Handle { handle } = ev;
        let _ = tx.try_send(Some(handle).filter(|h| !h.is_empty()));
    }
}

impl Dispatch<RepriseLockScreenV1, LockScreen> for State {
    fn event(
        state: &mut Self,
        object: &RepriseLockScreenV1,
        ev: reprise_lock_screen_v1::Event,
        lock: &LockScreen,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            reprise_lock_screen_v1::Event::Screen { name } => {
                lock.screens.lock().unwrap().push(name);
            }
            reprise_lock_screen_v1::Event::Done => {
                let screens = std::mem::take(&mut *lock.screens.lock().unwrap());
                let mut shared = state.shared.lock().unwrap();
                if object.is_alive() {
                    shared.lock_screens.insert(object.id(), screens.clone());
                }
                let _ = lock.events.try_send(LockEvent::Screens(screens));
            }
            reprise_lock_screen_v1::Event::Ended { reason } => {
                state.shared.lock().unwrap().lock_screens.remove(&object.id());
                lock.ended.store(true, Ordering::Release);
                let _ = lock.events.try_send(LockEvent::Ended(reason));
                lock.events.close();
                object.destroy();
            }
        }
    }
}

impl Dispatch<RepriseSandboxedV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &RepriseSandboxedV1,
        ev: reprise_sandboxed_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            reprise_sandboxed_v1::Event::App { app_id } => {
                state.sandboxed_pending.insert(app_id);
            }
            reprise_sandboxed_v1::Event::Done => {
                let now = std::mem::take(&mut state.sandboxed_pending);
                state.shared.lock().unwrap().sandboxed = Some(now);
                let _ = state.sandboxed_changed.try_send(());
            }
        }
    }
}

impl Dispatch<RepriseShortcutsV1, async_channel::Sender<ShortcutEvent>> for State {
    fn event(
        _: &mut Self,
        _: &RepriseShortcutsV1,
        ev: reprise_shortcuts_v1::Event,
        tx: &async_channel::Sender<ShortcutEvent>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let e = match ev {
            reprise_shortcuts_v1::Event::Activated { id, time_msec } => {
                ShortcutEvent::Activated { id, time: time_msec }
            }
            reprise_shortcuts_v1::Event::Deactivated { id, time_msec } => {
                ShortcutEvent::Deactivated { id, time: time_msec }
            }
            reprise_shortcuts_v1::Event::Changed => ShortcutEvent::Changed,
        };
        let _ = tx.try_send(e);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::inputproto::reprise_input_v1::Device;
    use std::sync::mpsc::{Sender, channel};
    use std::time::{Duration, Instant};

    pub(crate) fn send(sock: &mut UnixStream, object: u32, opcode: u32, body: &[u8]) {
        let size = (8 + body.len()) as u32;
        let mut msg = object.to_ne_bytes().to_vec();
        msg.extend((size << 16 | opcode).to_ne_bytes());
        msg.extend(body);
        sock.write_all(&msg).unwrap();
    }

    pub(crate) fn put_string(body: &mut Vec<u8>, s: &str) {
        body.extend((s.len() as u32 + 1).to_ne_bytes());
        body.extend(s.as_bytes());
        body.push(0);
        body.resize(body.len().next_multiple_of(4), 0);
    }

    fn get_string(body: &[u8]) -> String {
        let len = u32::from_ne_bytes(body[..4].try_into().unwrap()) as usize;
        String::from_utf8(body[4..4 + len - 1].to_vec()).unwrap()
    }

    fn global(sock: &mut UnixStream, registry: u32, name: u32, interface: &str, version: u32) {
        let mut body = name.to_ne_bytes().to_vec();
        put_string(&mut body, interface);
        body.extend(version.to_ne_bytes());
        send(sock, registry, 0, &body);
    }

    pub(crate) fn request(sock: &mut UnixStream) -> std::io::Result<(u32, u32, Vec<u8>)> {
        let mut head = [0u8; 8];
        sock.read_exact(&mut head)?;
        let object = u32::from_ne_bytes(head[..4].try_into().unwrap());
        let word = u32::from_ne_bytes(head[4..].try_into().unwrap());
        let mut body = vec![0u8; (word >> 16) as usize - 8];
        sock.read_exact(&mut body)?;
        Ok((object, word & 0xffff, body))
    }

    /// Just enough compositor for `Link::start_on`: the two globals it binds, `reprise_input_v1` at
    /// `version`, and an answer to each of `syncs` syncs, ignoring other requests. Returns the object id
    /// the client bound `reprise_input_v1` to.
    pub(crate) fn fake_compositor(sock: &mut UnixStream, syncs: usize, version: u32) -> u32 {
        fake_compositor_with(sock, syncs, version, false).input
    }

    /// The object ids a fake compositor's client bound.
    pub(crate) struct Bound {
        pub(crate) input: u32,
        /// `ext_data_control_manager_v1`, 0 unless offered.
        pub(crate) data_control: u32,
    }

    /// [`fake_compositor`], also offering `ext_data_control_manager_v1` and a seat when
    /// `clipboard`.
    pub(crate) fn fake_compositor_with(
        sock: &mut UnixStream,
        syncs: usize,
        version: u32,
        clipboard: bool,
    ) -> Bound {
        let mut answered = 0;
        let mut registry = 0;
        let mut bound = Bound { input: 0, data_control: 0 };
        while answered < syncs {
            let (object, opcode, body) = request(sock).unwrap();
            let new_id = || u32::from_ne_bytes(body[..4].try_into().unwrap());
            let last = || u32::from_ne_bytes(body[body.len() - 4..].try_into().unwrap());
            match (object, opcode) {
                (1, 0) => {
                    send(sock, new_id(), 0, &0u32.to_ne_bytes());
                    answered += 1;
                }
                (1, 1) => {
                    registry = new_id();
                    global(sock, registry, 1, "reprise_input_v1", version);
                    global(sock, registry, 2, "zxdg_output_manager_v1", 3);
                    if clipboard {
                        global(sock, registry, 3, "ext_data_control_manager_v1", 1);
                        global(sock, registry, 4, "wl_seat", 1);
                    }
                }
                (o, 0) if o == registry && new_id() == 1 => bound.input = last(),
                (o, 0) if o == registry && new_id() == 3 => bound.data_control = last(),
                _ => {}
            }
        }
        bound
    }

    pub(crate) fn answer_syncs(sock: &mut UnixStream) {
        while let Ok((object, opcode, body)) = request(sock) {
            answer_sync(sock, object, opcode, &body);
        }
    }

    pub(crate) fn answer_sync(sock: &mut UnixStream, object: u32, opcode: u32, body: &[u8]) {
        if (object, opcode) == (1, 0) {
            let callback = u32::from_ne_bytes(body[..4].try_into().unwrap());
            send(sock, callback, 0, &0u32.to_ne_bytes());
        }
    }

    /// A link that is no process's lifeline, on the client end of a fake compositor's socket.
    pub(crate) fn link_on(ours: UnixStream) -> Link {
        Link::start_on(Connection::from_socket(ours).unwrap(), false).unwrap()
    }

    /// A link on a compositor that does nothing with what it is asked.
    pub(crate) fn idle_link() -> Link {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            fake_compositor(&mut theirs, 2, 18);
            answer_syncs(&mut theirs);
        });
        link_on(ours)
    }

    /// [`idle_link`], told that `app` is sandboxed and has a window.
    pub(crate) fn link_listing(app: &str) -> Link {
        let link = idle_link();
        link.shared.lock().unwrap().sandboxed = Some([app.to_string()].into());
        link
    }

    /// A link on a fake compositor at `version`, which hangs up when the sender sends or drops.
    fn start_with_fake(version: u32) -> (Link, Sender<()>, std::thread::JoinHandle<()>) {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let (hang_up, hang_up_rx) = channel::<()>();
        let compositor = std::thread::spawn(move || {
            fake_compositor(&mut theirs, 2, version);
            let _ = hang_up_rx.recv();
        });
        let link = Link::start_on(Connection::from_socket(ours).unwrap(), false).unwrap();
        (link, hang_up, compositor)
    }

    #[test]
    fn a_compositor_too_old_for_the_portal_gets_no_link() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let _compositor = std::thread::spawn(move || {
            fake_compositor(&mut theirs, 1, 14);
            answer_syncs(&mut theirs);
        });
        let refused = Link::start_on(Connection::from_socket(ours).unwrap(), false).map(drop);
        assert!(matches!(&refused, Err(e) if e.contains("reprise_input_v1 v15")), "{refused:?}");
    }

    #[test]
    fn the_link_keeps_no_more_shortcuts_objects_than_the_compositor_takes() {
        let (link, _hang_up, _fake) = start_with_fake(15);
        let mut held: Vec<ShortcutsHandle> = (0..SHORTCUTS)
            .map(|i| {
                link.create_shortcuts("org.example.App")
                    .unwrap_or_else(|| panic!("object {i} is made"))
            })
            .collect();
        assert!(
            link.create_shortcuts("org.example.App").is_none(),
            "one past {SHORTCUTS} is refused"
        );
        held.pop();
        assert!(
            link.create_shortcuts("org.example.App").is_some(),
            "a dropped object frees its place"
        );
    }

    #[test]
    fn the_link_keeps_no_more_capture_objects_than_the_compositor_takes() {
        let (link, _hang_up, _fake) = start_with_fake(15);
        let mut held: Vec<CaptureHandle> = (0..CAPTURES)
            .map(|i| link.create_capture().unwrap_or_else(|| panic!("capture {i} is made")))
            .collect();
        assert!(link.create_capture().is_none(), "one past {CAPTURES} is refused");
        held.pop();
        assert!(link.create_capture().is_some(), "a dropped capture frees its place");
    }

    #[test]
    fn a_shortcuts_object_reports_its_events_and_dies_with_its_handle() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let compositor = std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 15);
            theirs.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let (shortcuts, app_id) = loop {
                let (object, opcode, body) = request(&mut theirs).unwrap();
                if (object, opcode) == (input, 3) {
                    let id = u32::from_ne_bytes(body[..4].try_into().unwrap());
                    break (id, get_string(&body[4..]));
                }
            };
            for (opcode, id, time) in [(0, "toggle", 10u32), (1, "toggle", 20)] {
                let mut body = Vec::new();
                put_string(&mut body, id);
                body.extend(time.to_ne_bytes());
                send(&mut theirs, shortcuts, opcode, &body);
            }
            send(&mut theirs, shortcuts, 2, &[]);
            let destroyed = std::iter::from_fn(|| request(&mut theirs).ok())
                .any(|(object, opcode, _)| (object, opcode) == (shortcuts, 0));
            (app_id, destroyed)
        });
        let link = Link::start_on(Connection::from_socket(ours).unwrap(), false).unwrap();
        let handle = link.create_shortcuts("org.example.Player").unwrap();
        let events = handle.events();
        let mut got = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        while got.len() < 3 && Instant::now() < deadline {
            match events.try_recv() {
                Ok(e) => got.push(e),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        assert_eq!(
            got,
            [
                ShortcutEvent::Activated { id: "toggle".into(), time: 10 },
                ShortcutEvent::Deactivated { id: "toggle".into(), time: 20 },
                ShortcutEvent::Changed,
            ],
            "the press, the release and the config change arrive in order"
        );
        drop(handle);
        let (app_id, destroyed) = compositor.join().unwrap();
        assert_eq!(app_id, "org.example.Player", "create_shortcuts carries the app id");
        assert!(destroyed, "dropping the handle destroys the object");
    }

    #[test]
    fn a_pick_hears_the_colour_and_dies_with_its_handle() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let compositor = std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 15);
            theirs.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let pick = loop {
                let (object, opcode, body) = request(&mut theirs).unwrap();
                if (object, opcode) == (input, 6) {
                    break u32::from_ne_bytes(body[..4].try_into().unwrap());
                }
            };
            send(&mut theirs, pick, 0, &0x0080_00ffu32.to_ne_bytes());
            std::iter::from_fn(|| request(&mut theirs).ok())
                .any(|(object, opcode, _)| (object, opcode) == (pick, 0))
        });
        let link = Link::start_on(Connection::from_socket(ours).unwrap(), false).unwrap();
        let handle = link.pick_color("");
        assert_eq!(zbus::block_on(handle.answer()), Some(0x0080_00ff));
        drop(handle);
        assert!(compositor.join().unwrap(), "dropping the handle destroys the object");
    }

    /// Answers the first `pick_area` with `area` (cancelled when None) and `active_window` with
    /// `window`; returns the app name `pick_area` carried and whether both objects were destroyed.
    pub(crate) fn fake_answers(
        mut theirs: UnixStream,
        area: Option<[i32; 4]>,
        window: &'static str,
    ) -> std::thread::JoinHandle<(String, bool)> {
        std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 15);
            theirs.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let (mut app, mut objects, mut destroyed) = (String::new(), Vec::new(), Vec::new());
            while objects.len() < 2 {
                let (object, opcode, body) = request(&mut theirs).unwrap();
                if object != input {
                    if objects.contains(&object) && opcode == 0 {
                        destroyed.push(object);
                    }
                    continue;
                }
                let new_id = || u32::from_ne_bytes(body[..4].try_into().unwrap());
                match opcode {
                    12 => {
                        let len = u32::from_ne_bytes(body[4..8].try_into().unwrap()) as usize;
                        app = String::from_utf8(body[8..8 + len - 1].to_vec()).unwrap();
                        match area {
                            Some(r) => {
                                send(&mut theirs, new_id(), 0, &r.map(i32::to_ne_bytes).concat())
                            }
                            None => send(&mut theirs, new_id(), 1, &[]),
                        }
                        objects.push(new_id());
                    }
                    13 => {
                        let mut body = Vec::new();
                        put_string(&mut body, window);
                        send(&mut theirs, new_id(), 0, &body);
                        objects.push(new_id());
                    }
                    _ => {}
                }
            }
            while destroyed.len() < 2 {
                match request(&mut theirs) {
                    Ok((o, 0, _)) if objects.contains(&o) => destroyed.push(o),
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            (app, destroyed.len() == 2)
        })
    }

    /// A compositor that answers the first `active_window` with `window` once `held` opens;
    /// returns whether the query object was destroyed.
    pub(crate) fn fake_held_window(
        mut theirs: UnixStream,
        held: &'static crate::tests::Gate,
        window: &'static str,
    ) -> std::thread::JoinHandle<bool> {
        std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 15);
            let query = loop {
                let (object, opcode, body) = request(&mut theirs).unwrap();
                if (object, opcode) == (input, 13) {
                    break u32::from_ne_bytes(body[..4].try_into().unwrap());
                }
            };
            held.wait();
            let mut body = Vec::new();
            put_string(&mut body, window);
            send(&mut theirs, query, 0, &body);
            theirs.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            loop {
                match request(&mut theirs) {
                    Ok((o, 0, _)) if o == query => return true,
                    Ok(_) => {}
                    Err(_) => return false,
                }
            }
        })
    }

    #[test]
    fn an_area_pick_hears_the_area_and_the_active_window_its_identifier() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let compositor = fake_answers(theirs, Some([10, 20, 300, 200]), "w7");
        let link = link_on(ours);
        let name = "Paint".repeat(1000);
        let area = link.pick_area(&name, "");
        assert_eq!(zbus::block_on(area.answer()), Some(Rect::new(10, 20, 300, 200)));
        let window = link.active_window();
        assert_eq!(zbus::block_on(window.answer()).as_deref(), Some("w7"));
        drop((area, window));
        let (app, destroyed) = compositor.join().unwrap();
        assert_eq!(app, name[..1024], "the name is cut to fit the compositor's buffer");
        assert!(destroyed, "dropping the handles destroys both objects");
    }

    #[test]
    fn a_cancelled_area_and_no_focused_window_answer_none() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let compositor = fake_answers(theirs, None, "");
        let link = link_on(ours);
        let area = link.pick_area("", "");
        assert_eq!(zbus::block_on(area.answer()), None);
        let window = link.active_window();
        assert_eq!(zbus::block_on(window.answer()), None);
        drop((area, window));
        compositor.join().unwrap();
    }

    /// A compositor that answers no `export_x11_window`; tells of each one asked for.
    pub(crate) fn never_exports(mut theirs: UnixStream) -> std::sync::mpsc::Receiver<()> {
        let (exporting, exported) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 15);
            while let Ok((object, opcode, _)) = request(&mut theirs) {
                if (object, opcode) == (input, 14) {
                    let _ = exporting.send(());
                }
            }
        });
        exported
    }

    /// A compositor that answers no `export_x11_window`; returns the windows asked for, up to
    /// and including `last`.
    pub(crate) fn fake_x11_exports_until(
        mut theirs: UnixStream,
        last: u32,
    ) -> std::thread::JoinHandle<Vec<u32>> {
        std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 15);
            theirs.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let mut windows = Vec::new();
            while let Ok((object, opcode, body)) = request(&mut theirs) {
                if (object, opcode) == (input, 14) {
                    let window = u32::from_ne_bytes(body[4..8].try_into().unwrap());
                    windows.push(window);
                    if window == last {
                        break;
                    }
                }
            }
            windows
        })
    }

    /// A compositor that answers the first `export_x11_window` with `handle`; returns the
    /// window and pid it carried and whether the export was destroyed.
    pub(crate) fn fake_x11_export(
        mut theirs: UnixStream,
        handle: &'static str,
    ) -> std::thread::JoinHandle<(u32, u32, bool)> {
        std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 15);
            theirs.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let (export, window, pid) = loop {
                let (object, opcode, body) = request(&mut theirs).unwrap();
                if (object, opcode) == (input, 14) {
                    let word =
                        |i: usize| u32::from_ne_bytes(body[i * 4..i * 4 + 4].try_into().unwrap());
                    break (word(0), word(1), word(2));
                }
            };
            let mut body = Vec::new();
            put_string(&mut body, handle);
            send(&mut theirs, export, 0, &body);
            let destroyed = std::iter::from_fn(|| request(&mut theirs).ok())
                .any(|(object, opcode, _)| (object, opcode) == (export, 0));
            (window, pid, destroyed)
        })
    }

    #[test]
    fn an_x11_export_names_the_window_and_pid_and_lasts_as_long_as_its_handle() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let compositor = fake_x11_export(theirs, "abc");
        let link = link_on(ours);
        let export = link.export_x11(0x3a0_0007, 4242);
        assert_eq!(zbus::block_on(export.answer()).as_deref(), Some("abc"));
        drop(export);
        assert_eq!(
            compositor.join().unwrap(),
            (0x3a0_0007, 4242, true),
            "dropping the handle destroys the export"
        );
    }

    #[test]
    fn a_refused_x11_export_answers_none() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let compositor = fake_x11_export(theirs, "");
        let link = link_on(ours);
        let export = link.export_x11(0x1f, 1);
        assert_eq!(zbus::block_on(export.answer()), None);
        drop(export);
        compositor.join().unwrap();
    }

    /// The requests `reprise_input_v1` gets until `stop` arrives: opcode and the string at
    /// `at` in the body, if any.
    #[test]
    fn only_a_v18_compositor_hears_what_a_prompt_or_pick_asks_and_for_whom() {
        const PICK_COLOR: u32 = 6;
        const DESCRIBE_PROMPT: u32 = 16;
        const CREATE_APP_KEYS: u32 = 10;
        let drive = |link: &Link| {
            let _keys = link.create_keys(Owner::App("org.example.Desk".into()));
            let _told = link.describe_prompt(77, Asks::Permission("org.example.Chat".into()));
            let _own = link.describe_prompt(78, Asks::Control("org.example.Desk".into()));
            let _pick = link.pick_color("org.example.Chat");
        };
        // The new id, the pid and the kind go before the app id.
        let at = |o| (o == DESCRIBE_PROMPT).then_some(12);
        let named = |app: &str| (DESCRIBE_PROMPT, Some(app.to_string()));
        let old = named_requests(17, PICK_COLOR, at, drive);
        assert_eq!(old, [(CREATE_APP_KEYS, None), (PICK_COLOR, None)]);
        let new = named_requests(18, PICK_COLOR, at, drive);
        let told = [named("org.example.Chat"), named("org.example.Desk")];
        assert_eq!(new[1..3], told);
    }

    fn named_requests(
        version: u32,
        stop: u32,
        at: impl Fn(u32) -> Option<usize> + Send + 'static,
        drive: impl FnOnce(&Link),
    ) -> Vec<(u32, Option<String>)> {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let compositor = std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, version);
            theirs.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let mut seen = Vec::new();
            loop {
                let (object, opcode, body) = request(&mut theirs).unwrap();
                if object != input {
                    continue;
                }
                let name = at(opcode).map(|i| {
                    let len = u32::from_ne_bytes(body[i..i + 4].try_into().unwrap()) as usize;
                    String::from_utf8(body[i + 4..i + 4 + len - 1].to_vec()).unwrap()
                });
                seen.push((opcode, name));
                if opcode == stop {
                    break seen;
                }
            }
        });
        let link = Link::start_on(Connection::from_socket(ours).unwrap(), false).unwrap();
        drive(&link);
        compositor.join().unwrap()
    }

    /// The requests on the first keys object until its destroy, after `drive` on a link to a
    /// compositor: opcode and body.
    fn keys_requests(drive: impl FnOnce(&Link)) -> Vec<(u32, Vec<u8>)> {
        const CREATE_KEYS: u32 = 4;
        const CREATE_APP_KEYS: u32 = 10;
        const DESTROY: u32 = 2;
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let compositor = std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 15);
            theirs.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let (mut keys, mut seen) = (None, Vec::new());
            loop {
                let (object, opcode, body) = request(&mut theirs).unwrap();
                if object == input && matches!(opcode, CREATE_KEYS | CREATE_APP_KEYS) {
                    keys = Some(u32::from_ne_bytes(body[..4].try_into().unwrap()));
                } else if Some(object) == keys {
                    seen.push((opcode, body));
                    if opcode == DESTROY {
                        break seen;
                    }
                }
            }
        });
        let link = Link::start_on(Connection::from_socket(ours).unwrap(), false).unwrap();
        drive(&link);
        compositor.join().unwrap()
    }

    #[test]
    fn a_keys_object_carries_the_pointer() {
        const MOTION: u32 = 3;
        const BUTTON: u32 = 5;
        const AXIS_DISCRETE: u32 = 7;
        let drive = |link: &Link| {
            let keys = link.create_keys(Owner::App("org.example.Remote".into()));
            keys.pointer(Pointer::Motion(1.5, -2.0));
            keys.pointer(Pointer::Button(0x110, true));
            keys.pointer(Pointer::Wheel { vertical: true, steps: -1 });
        };
        let words = |ws: &[i32]| ws.iter().flat_map(|w| w.to_ne_bytes()).collect::<Vec<u8>>();
        let seen = keys_requests(drive);
        assert_eq!(
            seen,
            [
                (MOTION, words(&[384, -512])),
                (BUTTON, words(&[0x110, 1])),
                (AXIS_DISCRETE, words(&[0, -1])),
                (2, Vec::new()),
            ]
        );
    }

    #[test]
    fn the_compositor_hears_which_app_an_input_object_serves() {
        const CREATE_KEYS: u32 = 4;
        const CONNECT_APP_SENDER: u32 = 9;
        const CREATE_APP_KEYS: u32 = 10;
        let at = |op| match op {
            CONNECT_APP_SENDER => Some(8),
            CREATE_APP_KEYS => Some(4),
            _ => None,
        };
        let app = || Owner::App("org.example.Remote".into());
        let seen = named_requests(15, CREATE_APP_KEYS, at, |link| {
            let (fd, _peer) = UnixStream::pair().unwrap();
            let _server_keys = link.create_keys(Owner::Server);
            let _eis = link.connect_sender(fd.into(), Device::Keyboard as u32, app());
            let _keys = link.create_keys(app());
            std::thread::sleep(Duration::from_millis(50));
        });
        let named = Some("org.example.Remote".to_string());
        assert_eq!(
            seen,
            [(CREATE_KEYS, None), (CONNECT_APP_SENDER, named.clone()), (CREATE_APP_KEYS, named)]
        );
    }

    #[test]
    fn only_the_remote_desktop_servers_sender_is_a_remote_session() {
        let app = Owner::App("org.example.App".into());
        for (owner, sent) in [(Owner::Server, (0, 3)), (app, (9, Device::Keyboard as u32))] {
            let (ours, mut theirs) = UnixStream::pair().unwrap();
            let compositor = std::thread::spawn(move || {
                let input = fake_compositor(&mut theirs, 2, 15);
                theirs.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
                loop {
                    let (object, opcode, body) = request(&mut theirs).unwrap();
                    if object == input && matches!(opcode, 0 | 9) {
                        break (opcode, u32::from_ne_bytes(body[4..8].try_into().unwrap()));
                    }
                }
            });
            let link = Link::start_on(Connection::from_socket(ours).unwrap(), false).unwrap();
            let (fd, _peer) = UnixStream::pair().unwrap();
            let _eis = link.connect_sender(fd.into(), Device::Keyboard as u32, owner);
            assert_eq!(compositor.join().unwrap(), sent, "request and its kind or devices");
        }
    }

    #[test]
    fn a_receiver_is_offered_only_the_devices_its_session_holds() {
        for devices in [Device::Pointer as u32, Device::Keyboard as u32 | Device::Pointer as u32] {
            let (ours, mut theirs) = UnixStream::pair().unwrap();
            let compositor = std::thread::spawn(move || {
                let input = fake_compositor(&mut theirs, 2, 15);
                theirs.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
                loop {
                    let (object, opcode, body) = request(&mut theirs).unwrap();
                    if (object, opcode) == (input, 0) {
                        let word =
                            |i: usize| u32::from_ne_bytes(body[i..i + 4].try_into().unwrap());
                        break (word(4), word(12));
                    }
                }
            });
            let link = Link::start_on(Connection::from_socket(ours).unwrap(), false).unwrap();
            let capture = link.create_capture().unwrap();
            let (fd, _peer) = UnixStream::pair().unwrap();
            let _eis = capture.connect_receiver(fd.into(), devices);
            assert_eq!(compositor.join().unwrap(), (Kind::Receiver as u32, devices));
        }
    }

    #[test]
    fn requests_held_by_a_full_socket_go_out_when_it_drains() {
        const REQUESTS: usize = 100;
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        // The kernel raises this to its minimum send buffer, which a handful of one-request writes fill.
        let size: libc::c_int = 1;
        // SAFETY: `ours` is an open socket and `size` is a c_int that outlives the call.
        let set = unsafe {
            libc::setsockopt(
                ours.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_SNDBUF,
                (&size as *const libc::c_int).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        assert_eq!(set, 0, "SO_SNDBUF is set");
        let (drain, drain_rx) = channel::<()>();
        let compositor = std::thread::spawn(move || {
            fake_compositor(&mut theirs, 2, 15);
            drain_rx.recv().unwrap();
            theirs.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut received = 0;
            while received < REQUESTS && request(&mut theirs).is_ok() {
                received += 1;
            }
            received
        });
        let link = Link::start_on(Connection::from_socket(ours).unwrap(), false).unwrap();
        let keys: Vec<KeysHandle> = (0..REQUESTS)
            .map(|_| {
                let k = link.create_keys(Owner::Server);
                std::thread::sleep(Duration::from_millis(1));
                k
            })
            .collect();
        drain.send(()).unwrap();
        assert_eq!(
            compositor.join().unwrap(),
            REQUESTS,
            "every create_keys reaches the compositor once it reads"
        );
        drop(keys);
    }

    #[test]
    fn a_session_receives_only_a_type_it_was_shown_of_the_current_copy() {
        const SECRET: u32 = 0xff00_0000;
        const COPY: u32 = 0xff00_0001;
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let mut events = theirs.try_clone().unwrap();
        let (manager_tx, manager) = channel();
        let (heard, hear) = channel();
        std::thread::spawn(move || {
            manager_tx.send(fake_compositor_with(&mut theirs, 2, 15, true).data_control).unwrap();
            while let Ok(r) = request(&mut theirs) {
                let _ = heard.send(r);
            }
        });
        let link = link_on(ours);
        let clip = link.create_clipboard().expect("the compositor offers data control");
        let manager = manager.recv().unwrap();
        let device = loop {
            let (object, opcode, body) = hear.recv_timeout(Duration::from_secs(60)).unwrap();
            if object == manager && opcode == 1 {
                break u32::from_ne_bytes(body[..4].try_into().unwrap());
            }
        };
        let mut copied = |offer: u32, mimes: &[&str]| {
            send(&mut events, device, 0, &offer.to_ne_bytes());
            for m in mimes {
                let mut body = Vec::new();
                put_string(&mut body, m);
                send(&mut events, offer, 0, &body);
            }
            send(&mut events, device, 1, &offer.to_ne_bytes());
            match clip.events().recv_blocking().unwrap() {
                ClipEvent::Owner { mimes, own: false } => mimes,
                other => panic!("a foreign copy, not {other:?}"),
            }
        };
        let receive = |mime: &str| {
            let (reader, sink) = std::io::pipe().unwrap();
            clip.receive(mime.to_string(), sink.into());
            reader
        };

        let secret = copied(SECRET, &["text/plain", "x-kde-passwordManagerHint"]);
        assert!(secret.is_empty(), "a password manager's copy shows no types");
        let mut unread = receive("text/plain");
        let shown = copied(COPY, &["text/plain", "application/x-reprise-sandboxed"]);
        assert_eq!(shown, ["text/plain"]);
        receive("application/x-reprise-sandboxed");
        receive("image/png");
        receive("text/plain");

        let mut received = Vec::new();
        while received.last().is_none_or(|(o, _)| *o != COPY) {
            let (object, opcode, body) = hear.recv_timeout(Duration::from_secs(60)).unwrap();
            if [SECRET, COPY].contains(&object) && opcode == 0 {
                received.push((object, get_string(&body)));
            }
        }
        assert_eq!(
            received,
            [(COPY, "text/plain".to_string())],
            "only a shown type of the current copy is asked for"
        );
        let mut got = Vec::new();
        unread.read_to_end(&mut got).unwrap();
        assert!(got.is_empty(), "the secret copy's read closes unwritten");
    }

    #[test]
    fn a_lock_screen_that_goes_while_its_done_is_read_lists_no_screens() {
        const NAME: &str = "REMOTE-1";
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let (say_done, done) = channel::<()>();
        std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 18);
            let lock = loop {
                let (object, opcode, body) = request(&mut theirs).unwrap();
                if (object, opcode) == (input, reprise_input_v1::REQ_LOCK_SCREEN_OPCODE.into()) {
                    break u32::from_ne_bytes(body[..4].try_into().unwrap());
                }
            };
            let mut name = Vec::new();
            put_string(&mut name, NAME);
            send(&mut theirs, lock, reprise_lock_screen_v1::EVT_SCREEN_OPCODE.into(), &name);
            done.recv().unwrap();
            send(&mut theirs, lock, reprise_lock_screen_v1::EVT_DONE_OPCODE.into(), &[]);
            answer_syncs(&mut theirs);
        });
        let link = link_on(ours);
        let lock = link.lock_screen(&[]);
        let heard = &lock.object.data::<LockScreen>().unwrap().screens;
        let until_heard = |names: usize| {
            let end = Instant::now() + Duration::from_secs(60);
            while heard.lock().unwrap().len() != names {
                assert!(Instant::now() < end, "never {names} names");
                std::thread::yield_now();
            }
        };
        until_heard(1);
        let mut shared = link.shared.lock().unwrap();
        say_done.send(()).unwrap();
        // The reader has taken the names and waits for `shared`; the handle's drop is ahead of it.
        until_heard(0);
        shared.lock_screens.remove(&lock.object.id());
        lock.object.destroy();
        drop(shared);
        let told = lock.events().recv_blocking().unwrap();
        assert_eq!(told, LockEvent::Screens(vec![NAME.to_string()]));
        assert_eq!(link.lock_mode_screens(), None);
    }

    #[test]
    fn the_compositor_hears_a_prompts_kind_a_picks_asker_and_a_lock_screens_end() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let compositor = std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 18);
            let heard: Vec<_> = std::iter::from_fn(|| request(&mut theirs).ok()).collect();
            (input, heard)
        });
        let link = link_on(ours);
        drop(link.describe_prompt(77, Asks::Permission("org.example.Chat".into())));
        drop(link.describe_prompt(78, Asks::Control("org.example.Desk".into())));
        drop(link.pick_color("org.example.Chat"));
        drop(link.pick_area("Paint", "org.example.Paint"));
        drop(link.lock_screen(&[]));
        drop(link);
        let (input, heard) = compositor.join().unwrap();
        let word =
            |body: &[u8], i: usize| u32::from_ne_bytes(body[i * 4..][..4].try_into().unwrap());
        let asked = |opcode: u16| {
            let asked = heard.iter().filter(move |r| (r.0, r.1) == (input, opcode.into()));
            asked.map(|r| &r.2)
        };
        let kinds: Vec<_> = asked(reprise_input_v1::REQ_DESCRIBE_PROMPT_OPCODE)
            .map(|body| (word(body, 1), word(body, 2)))
            .collect();
        let want = [(77, PromptKind::Permission), (78, PromptKind::Control)];
        assert_eq!(kinds, want.map(|(pid, kind)| (pid, kind.into())));
        let next = |opcode: u16| {
            let object = word(asked(opcode).next().unwrap(), 0);
            heard.iter().filter(move |r| r.0 == object)
        };
        for (pick, asker) in [
            (reprise_input_v1::REQ_PICK_COLOR_OPCODE, "org.example.Chat"),
            (reprise_input_v1::REQ_PICK_AREA_OPCODE, "org.example.Paint"),
        ] {
            assert!(next(pick).any(|r| r.2.len() > 4 && get_string(&r.2) == asker), "{asker}");
        }
        let last = next(reprise_input_v1::REQ_LOCK_SCREEN_OPCODE).next_back().unwrap();
        assert_eq!(last.1, u32::from(reprise_lock_screen_v1::REQ_DESTROY_OPCODE), "{last:?}");
    }
}
