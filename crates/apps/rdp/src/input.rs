//! The client's keyboard and mouse, sent into the session as a libei sender on the portal
//! session's EIS socket. Unicode keys go as `ei_text` keysyms.

use crate::geometry::{self, Region};
use crate::keymap::{self, Locks, Scancodes, Utf16};
use crate::layout::{Layout, SharedDesk};
use crate::portal::Grant;
use ironrdp_pdu::input::fast_path::SynchronizeFlags;
use ironrdp_server::{KeyboardEvent, MouseButton, MouseEvent, RdpServerInputHandler};
use reis::PendingRequestResult;
use reis::ei;
use reis::event::{DeviceCapability, EiEvent, EiEventConverter};
use reis::handshake::EiHandshaker;
use std::collections::VecDeque;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const BTN_SIDE: u32 = 0x113;
const BTN_EXTRA: u32 = 0x114;

fn evdev_button(button: MouseButton) -> Option<u32> {
    match button {
        MouseButton::Left => Some(BTN_LEFT),
        MouseButton::Right => Some(BTN_RIGHT),
        MouseButton::Middle => Some(BTN_MIDDLE),
        MouseButton::X1 => Some(BTN_SIDE),
        MouseButton::X2 => Some(BTN_EXTRA),
        _ => None,
    }
}

/// xkb's Lock and Mod2 bits in a modifier mask: Caps Lock and Num Lock in every keymap.
const MOD_LOCK: u32 = 1 << 1;
const MOD_NUM: u32 = 1 << 4;

/// The libei discrete scroll of an RDP wheel rotation: both count 120 per notch, but RDP's
/// positive turn scrolls up.
pub fn wheel(value: i16) -> i32 {
    -i32::from(value)
}

/// 120ths of a notch from FreeRDP advanced-input wheel values, which carry them in 16.16 fixed
/// point. The fraction left over adds to the next value.
#[derive(Default)]
struct AinputWheel(i64);

impl AinputWheel {
    fn add(&mut self, value: i32) -> i32 {
        let total = self.0 + i64::from(value);
        self.0 = total % 0x1_0000;
        (total / 0x1_0000) as i32
    }
}

/// Something the client holds down, let go of with a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    Key(u32),
    Button(u32),
}

/// What the client holds down, so a disconnect lets go of all of it.
#[derive(Default)]
pub struct Held(Vec<Release>);

impl Held {
    /// False when it was already down: a client's key repeat.
    pub fn press(&mut self, what: Release) -> bool {
        if self.0.contains(&what) {
            return false;
        }
        self.0.push(what);
        true
    }

    pub fn release(&mut self, what: Release) {
        self.0.retain(|&h| h != what);
    }

    fn release_keys(&mut self, which: fn(u32) -> bool) -> Vec<Release> {
        self.0.extract_if(.., |h| matches!(*h, Release::Key(k) if which(k))).collect()
    }

    pub fn release_all(&mut self) -> Vec<Release> {
        std::mem::take(&mut self.0)
    }
}

/// How long after a client move the picture's pointer may still show where it was.
const RECENT: Duration = Duration::from_millis(250);
const ONE_FRAME: Duration = Duration::from_micros(16_667);

/// Where the client put its pointer lately, in its own pixels, so the pointer position the
/// picture reports is not sent back to the client that caused it.
#[derive(Default)]
pub struct Moves(VecDeque<(Instant, (u16, u16))>);

impl Moves {
    pub fn moved(&mut self, to: (u16, u16), now: Instant) {
        while self.0.len() > 1
            && self.0.front().is_some_and(|&(at, _)| now.duration_since(at) > RECENT)
        {
            self.0.pop_front();
        }
        self.0.push_back((now, to));
    }

    /// Whether the picture's pointer at `p` only follows the client's own moves: it is where the
    /// client last put it or put it lately, or the client moved it within the last frame.
    pub fn is_echo(&self, p: (u16, u16), now: Instant) -> bool {
        let Some(&(last_at, last)) = self.0.back() else {
            return false;
        };
        now.duration_since(last_at) < ONE_FRAME
            || near(p, last)
            || (self.0.iter()).any(|&(at, q)| now.duration_since(at) <= RECENT && near(p, q))
    }

    /// When an echo at `p` stops being one if the client moves no more; None when it is where
    /// the client last put the pointer, which stays an echo.
    pub fn echo_ends(&self, p: (u16, u16)) -> Option<Instant> {
        let &(last_at, last) = self.0.back()?;
        if near(p, last) {
            return None;
        }
        let lately = self.0.iter().filter(|&&(_, q)| near(p, q));
        Some(lately.map(|&(at, _)| at + RECENT).fold(last_at + ONE_FRAME, Instant::max))
    }

    /// The client was sent the pointer's position: its own moves no longer say where it is.
    pub fn sent(&mut self) {
        self.0.clear();
    }

    fn last(&self) -> Option<(u16, u16)> {
        self.0.back().map(|&(_, at)| at)
    }
}

fn near(p: (u16, u16), q: (u16, u16)) -> bool {
    p.0.abs_diff(q.0) <= 1 && p.1.abs_diff(q.1) <= 1
}

pub type SharedMoves = Arc<Mutex<Moves>>;

/// The time on tokio's clock, which tests can pause.
pub fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}

/// Where the client has its pointer, in its own pixels; None when only the session knows.
type At = Option<(u16, u16)>;

#[derive(Debug, PartialEq)]
pub enum Event {
    Key(u32, bool),
    /// A character to type: down and up.
    Keysym(u32),
    Button(u32, bool, At),
    /// A point on the picture, in the client's pixels.
    Move(u16, u16),
    /// libei discrete scroll, 120 per notch.
    Wheel(i32, i32, At),
    Sync(Locks),
}

/// The id of the connection whose Synchronize sets the session's lock keys; 0 while none has.
#[derive(Clone, Default)]
pub struct SyncOwner(Arc<AtomicU64>);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl SyncOwner {
    /// Whether `id` owns sync, claiming it when nobody does.
    fn claim(&self, id: u64) -> bool {
        match self.0.compare_exchange(0, id, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => true,
            Err(owner) => owner == id,
        }
    }

    fn release(&self, id: u64) {
        let _ = (self.0).compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// The connection's input handler. Events queue until the portal session is open.
pub struct Input {
    id: u64,
    owner: SyncOwner,
    events: UnboundedSender<Event>,
    held: Held,
    scancodes: Scancodes,
    typed: Utf16,
    /// The client sent a character: its letters come as keys only while Ctrl, Alt or Super is down.
    sends_text: bool,
    /// The last key event let go of Caps Lock.
    after_caps: bool,
    wheel_x: AinputWheel,
    wheel_y: AinputWheel,
    moves: SharedMoves,
}

/// The receiving side of an [`Input`], for the display that opens the portal session.
pub struct Feed {
    pub events: UnboundedReceiver<Event>,
    pub moves: SharedMoves,
}

impl Input {
    pub fn new(owner: SyncOwner) -> (Input, Feed) {
        let (tx, rx) = unbounded_channel();
        let moves = SharedMoves::default();
        let input = Input {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            owner,
            events: tx,
            held: Held::default(),
            scancodes: Scancodes::default(),
            typed: Utf16::default(),
            sends_text: false,
            after_caps: false,
            wheel_x: AinputWheel::default(),
            wheel_y: AinputWheel::default(),
            moves: moves.clone(),
        };
        (input, Feed { events: rx, moves })
    }

    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn move_to(&mut self, x: u16, y: u16) {
        self.moves.lock().unwrap().moved((x, y), now());
        self.send(Event::Move(x, y));
    }

    fn at(&self) -> At {
        self.moves.lock().unwrap().last()
    }

    fn wheel(&self, dx: i32, dy: i32) {
        self.send(Event::Wheel(dx, dy, self.at()));
    }

    fn send_held(&self, what: Release, pressed: bool) {
        self.send(match what {
            Release::Key(k) => Event::Key(k, pressed),
            Release::Button(b) => Event::Button(b, pressed, self.at()),
        });
    }

    fn press(&mut self, what: Release) {
        if self.held.press(what) {
            self.send_held(what, true);
        }
    }

    fn release(&mut self, what: Release) {
        self.held.release(what);
        self.send_held(what, false);
    }

    fn release_keys(&mut self, which: fn(u32) -> bool) {
        for key in self.held.release_keys(which) {
            self.send_held(key, false);
        }
    }

    fn text_event(&mut self) {
        self.sends_text = true;
        self.release_keys(keymap::types);
    }

    fn button(&mut self, button: u32, pressed: bool) {
        match pressed {
            true => self.press(Release::Button(button)),
            false => self.release(Release::Button(button)),
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.owner.release(self.id);
        for what in self.held.release_all() {
            self.send_held(what, false);
        }
    }
}

impl RdpServerInputHandler for Input {
    fn keyboard(&mut self, event: KeyboardEvent) {
        let after_caps = std::mem::take(&mut self.after_caps);
        match event {
            KeyboardEvent::Pressed { code, extended, extended1 } => {
                match self.scancodes.key(code, extended, extended1) {
                    Some(key) => self.press(Release::Key(key)),
                    None => log::debug!("scancode {code:#x} (extended {extended}) sends no key"),
                }
            }
            KeyboardEvent::Released { code, extended, extended1 } => {
                if let Some(key) = self.scancodes.key(code, extended, extended1) {
                    self.release(Release::Key(key));
                    self.after_caps = key == keymap::CAPS_LOCK;
                    // IronRDP's web client sends nothing for a letter let go after its Ctrl.
                    if self.sends_text && !keymap::types(key) {
                        self.release_keys(keymap::types);
                    }
                }
            }
            KeyboardEvent::UnicodePressed(unit) => {
                self.text_event();
                if let Some(sym) = self.typed.push(unit) {
                    self.send(Event::Keysym(sym));
                }
            }
            // It names the character that Shift and the layout give by then, also for a letter that
            // went down as its key with Ctrl.
            KeyboardEvent::UnicodeReleased(_) => self.text_event(),
            KeyboardEvent::Synchronize(flags) => {
                // Sets every key up (MS-RDPBCGR 2.2.8.1.1.3.1.1.5), but FreeRDP up to 3.14 also
                // sends one after each Caps Lock, whatever else is held.
                if !after_caps {
                    self.release_keys(|_| true);
                }
                if self.owner.claim(self.id) {
                    self.send(Event::Sync(Locks {
                        caps: flags.contains(SynchronizeFlags::CAPS_LOCK),
                        num: flags.contains(SynchronizeFlags::NUM_LOCK),
                    }));
                } else {
                    log::debug!("another viewer sets the lock keys; this one's are dropped");
                }
            }
        }
    }

    fn mouse(&mut self, event: MouseEvent) {
        match event {
            MouseEvent::Move { x, y } => self.move_to(x, y),
            MouseEvent::Button { x, y, button, pressed } => match evdev_button(button) {
                Some(code) => {
                    if self.at() != Some((x, y)) {
                        self.move_to(x, y);
                    }
                    self.button(code, pressed);
                }
                None => log::debug!("{button:?} is not sent"),
            },
            MouseEvent::ButtonRel { button, pressed, .. } => match evdev_button(button) {
                Some(code) => self.button(code, pressed),
                None => log::debug!("{button:?} is not sent"),
            },
            MouseEvent::VerticalScroll { value } => self.wheel(0, wheel(value)),
            MouseEvent::Scroll { x, y } => {
                let (dx, dy) = (self.wheel_x.add(x), -self.wheel_y.add(y));
                if (dx, dy) != (0, 0) {
                    self.wheel(dx, dy);
                }
            }
            MouseEvent::HorizontalScroll { value } => self.wheel(i32::from(value), 0),
            MouseEvent::RelMove { .. } => log::debug!("relative pointer motion is not sent"),
            other => log::debug!("{other:?} is not sent"),
        }
    }
}

/// Send `feed`'s events into the session of the grant `grants` holds until the client's input ends,
/// moving to each grant the screens are shared again with. Runs on the connection's `LocalSet`.
pub async fn serve(
    mut grants: watch::Receiver<Arc<Grant>>,
    mut events: UnboundedReceiver<Event>,
    desk: SharedDesk,
) {
    loop {
        let grant = grants.borrow_and_update().clone();
        match Sender::run(&grant, &mut events, &desk, &mut grants).await {
            Ok(Ran::FeedEnded) => return,
            Ok(Ran::Moved) => continue,
            Ok(Ran::SessionEnded) => {}
            Err(e) => log::warn!("remote input stopped: {e}"),
        }
        drop(grant);
        loop {
            tokio::select! {
                Ok(()) = grants.changed() => break,
                event = events.recv() => if event.is_none() {
                    return;
                },
            }
        }
    }
}

enum Ran {
    FeedEnded,
    SessionEnded,
    /// Another grant took over. The session lets go of what it held as its socket closes.
    Moved,
}

/// The EIS connection as a sender: one keyboard and one absolute pointer device.
struct Sender<'a> {
    grant: &'a Grant,
    desk: &'a SharedDesk,
    events: Option<EiEventConverter>,
    keyboard: Option<reis::event::Device>,
    pointer: Option<reis::event::Device>,
    sequence: u32,
    locks: Option<Locks>,
    wanted: Option<Locks>,
}

impl<'a> Sender<'a> {
    async fn run(
        grant: &'a Grant,
        feed: &mut UnboundedReceiver<Event>,
        desk: &'a SharedDesk,
        grants: &mut watch::Receiver<Arc<Grant>>,
    ) -> Result<Ran, String> {
        let fd = grant.eis_fd.try_clone().map_err(|e| e.to_string())?;
        let context = ei::Context::new(UnixStream::from(fd)).map_err(|e| e.to_string())?;
        // SAFETY: the clone shares the context's socket, which stays open while any clone lives,
        // and its `as_raw_fd` always names that socket.
        let socket =
            unsafe { AsyncFd::register_with_interest(context.clone(), Interest::READABLE) }
                .map_err(|e| e.to_string())?;
        let mut handshaker =
            EiHandshaker::new("Remote Desktop", ei::handshake::ContextType::Sender);
        let mut sender = Sender {
            grant,
            desk,
            events: None,
            keyboard: None,
            pointer: None,
            sequence: 0,
            locks: None,
            wanted: None,
        };
        let mut waiting = Vec::new();
        loop {
            tokio::select! {
                // First: the desk already has the new grant's screens.
                biased;
                Ok(()) = grants.changed() => return Ok(Ran::Moved),
                readable = socket.readable() => {
                    let mut guard = readable.map_err(|e| e.to_string())?;
                    match context.read() {
                        Ok(_) => guard.clear_ready(),
                        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                            log::info!("the session ended remote input");
                            return Ok(Ran::SessionEnded);
                        }
                        Err(e) => return Err(e.to_string()),
                    }
                    while let Some(pending) = context.pending_event() {
                        let event = match pending {
                            PendingRequestResult::Request(event) => event,
                            PendingRequestResult::ParseError(e) => return Err(e.to_string()),
                            PendingRequestResult::InvalidObject(_) => continue,
                        };
                        match &mut sender.events {
                            Some(converter) => converter.handle_event(event).map_err(|e| e.to_string())?,
                            None => {
                                if let Some(resp) = handshaker.handle_event(event).map_err(|e| e.to_string())? {
                                    sender.events = Some(EiEventConverter::new(&context, resp));
                                }
                            }
                        }
                    }
                    if !sender.session_events() {
                        return Ok(Ran::SessionEnded);
                    }
                    sender.flush(&mut waiting);
                }
                event = feed.recv() => match event {
                    Some(event) => {
                        waiting.push(event);
                        sender.flush(&mut waiting);
                    }
                    None => {
                        let _ = context.flush();
                        return Ok(Ran::FeedEnded);
                    }
                },
            }
            let _ = context.flush();
        }
    }

    /// Sends what waits, in order, once the keyboard and the pointer are both there.
    fn flush(&mut self, waiting: &mut Vec<Event>) {
        if self.keyboard.is_some() && self.pointer.is_some() {
            waiting.drain(..).for_each(|event| self.send(event));
        }
    }

    /// False once the session disconnected.
    fn session_events(&mut self) -> bool {
        while let Some(event) = self.events.as_mut().and_then(|c| c.next_event()) {
            match event {
                EiEvent::SeatAdded(added) => added.seat.bind_capabilities(
                    DeviceCapability::Keyboard
                        | DeviceCapability::Text
                        | DeviceCapability::PointerAbsolute
                        | DeviceCapability::Button
                        | DeviceCapability::Scroll,
                ),
                EiEvent::DeviceResumed(resumed) => {
                    let device = resumed.device;
                    let keyboard = device.has_capability(DeviceCapability::Keyboard);
                    let pointer = device.has_capability(DeviceCapability::PointerAbsolute);
                    if !keyboard && !pointer {
                        continue;
                    }
                    device.device().start_emulating(resumed.serial, self.sequence);
                    self.sequence = self.sequence.wrapping_add(1);
                    if keyboard {
                        self.keyboard = Some(device.clone());
                    }
                    if pointer {
                        self.pointer = Some(device);
                    }
                }
                EiEvent::DevicePaused(reis::event::DevicePaused { device, .. })
                | EiEvent::DeviceRemoved(reis::event::DeviceRemoved { device }) => {
                    for slot in [&mut self.keyboard, &mut self.pointer] {
                        if slot.as_ref() == Some(&device) {
                            *slot = None;
                        }
                    }
                }
                EiEvent::KeyboardModifiers(m) => {
                    self.locks = Some(Locks {
                        caps: m.locked & MOD_LOCK != 0,
                        num: m.locked & MOD_NUM != 0,
                    });
                    if let Some(wanted) = self.wanted.take() {
                        self.sync(wanted);
                    }
                }
                EiEvent::Disconnected(d) => {
                    log::info!("the session ended remote input: {:?}", d.reason);
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    fn send(&mut self, event: Event) {
        match event {
            Event::Key(key, pressed) => self.key(key, pressed),
            Event::Keysym(sym) => self.keysym(sym),
            // The session's pointer still lies on the last window that the client pointed at.
            Event::Button(_, true, Some(at)) | Event::Wheel(_, _, Some(at))
                if self.logical(at).is_none() => {}
            Event::Button(button, pressed, _) => self.on_pointer(|d| {
                let state = match pressed {
                    true => ei::button::ButtonState::Press,
                    false => ei::button::ButtonState::Released,
                };
                d.interface::<ei::Button>().map(|b| b.button(button, state))
            }),
            Event::Move(x, y) => {
                let Some((x, y)) = self.logical((x, y)) else {
                    return;
                };
                self.on_pointer(|d| {
                    (d.interface::<ei::PointerAbsolute>())
                        .map(|p| p.motion_absolute(x as f32, y as f32))
                });
            }
            Event::Wheel(dx, dy, _) => {
                self.on_pointer(|d| d.interface::<ei::Scroll>().map(|s| s.scroll_discrete(dx, dy)))
            }
            Event::Sync(wanted) => self.sync(wanted),
        }
    }

    fn key(&self, key: u32, pressed: bool) {
        let Some(device) = &self.keyboard else {
            return;
        };
        if let Some(keyboard) = device.interface::<ei::Keyboard>() {
            keyboard.key(key, key_state(pressed));
            self.frame(device);
        }
    }

    fn keysym(&self, sym: u32) {
        let Some(device) = &self.keyboard else {
            return;
        };
        let Some(text) = device.interface::<ei::Text>() else {
            log::debug!("the session takes no text; a keysym is dropped");
            return;
        };
        for pressed in [true, false] {
            text.keysym(sym, key_state(pressed));
            self.frame(device);
        }
    }

    /// Waits for the session's lock state if it is not known.
    fn sync(&mut self, wanted: Locks) {
        let Some(current) = self.locks else {
            self.wanted = Some(wanted);
            return;
        };
        for key in keymap::sync_toggles(current, wanted) {
            self.key(key, true);
            self.key(key, false);
        }
        self.locks = Some(wanted);
    }

    fn on_pointer(&self, emit: impl FnOnce(&reis::event::Device) -> Option<()>) {
        if let Some(device) = &self.pointer
            && emit(device).is_some()
        {
            self.frame(device);
        }
    }

    fn frame(&self, device: &reis::event::Device) {
        let serial = self.events.as_ref().map_or(0, |c| c.connection().serial());
        device.device().frame(serial, now_us());
    }

    /// [`to_logical`] on the screens as they lie now.
    fn logical(&self, p: (u16, u16)) -> Option<(f64, f64)> {
        let pointer = self.pointer.as_ref()?;
        let desk = self.desk.lock().unwrap();
        to_logical(desk.layout(), p, |screen| self.region(pointer, screen))
    }

    /// Shared screen `screen`'s region on `pointer`, or where the portal said it was.
    fn region(&self, pointer: &reis::event::Device, screen: usize) -> Region {
        let screen = &self.grant.screens[screen];
        let shared = pointer
            .regions()
            .iter()
            .find(|r| r.mapping_id.is_some() && r.mapping_id == screen.mapping_id);
        match shared {
            Some(r) => Region { x: r.x as i32, y: r.y as i32, width: r.width, height: r.height },
            None => Region {
                x: screen.position.0,
                y: screen.position.1,
                width: screen.size.0,
                height: screen.size.1,
            },
        }
    }
}

/// The logical layout point under client point `p`: on the screen `layout` draws there, whose
/// place in the layout `region` gives. None outside every screen.
fn to_logical(
    layout: &Layout,
    p: (u16, u16),
    region: impl Fn(usize) -> Region,
) -> Option<(f64, f64)> {
    let (screen, at) = layout.to_screen(p)?;
    Some(geometry::to_logical(at, layout.pixels(screen)?, region(screen)))
}

fn key_state(pressed: bool) -> ei::keyboard::KeyState {
    match pressed {
        true => ei::keyboard::KeyState::Press,
        false => ei::keyboard::KeyState::Released,
    }
}

/// CLOCK_MONOTONIC in microseconds, libei's event time.
fn now_us() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `ts` is a valid timespec for clock_gettime to fill.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    (ts.tv_sec as u64) * 1_000_000 + (ts.tv_nsec as u64) / 1_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Desk, Pairing, ScreenRect};
    use crate::portal::{Screen, tests::screen};
    use ironrdp_ainput::MouseEventFlags as A;
    use ironrdp_pdu::gcc::{Monitor, MonitorFlags};
    use ironrdp_pdu::input::fast_path::KeyboardFlags;
    use ironrdp_pdu::input::mouse::PointerFlags;
    use ironrdp_pdu::input::mouse_x::PointerXFlags;
    use ironrdp_pdu::input::{MousePdu, MouseXPdu};
    use reis::eis;
    use reis::handshake::EisHandshaker;
    use reis::request::{EisRequest, EisRequestConverter};
    use std::io::ErrorKind;
    use tokio::task::LocalSet;

    #[test]
    fn an_advanced_input_notch_down_is_120_down() {
        let (mut input, mut feed) = Input::new(SyncOwner::default());
        input.mouse(MouseEvent::Scroll { x: 0, y: -120 << 16 });
        input.mouse(MouseEvent::Scroll { x: 120 << 16, y: 0 });
        assert_eq!(feed.events.try_recv(), Ok(Event::Wheel(0, 120, None)));
        assert_eq!(feed.events.try_recv(), Ok(Event::Wheel(120, 0, None)), "right");
    }

    fn sent(feed: &mut Feed) -> Vec<Event> {
        std::iter::from_fn(|| feed.events.try_recv().ok()).collect()
    }

    fn pointer_pdu(flags: PointerFlags, wheel: i16) -> MouseEvent {
        MouseEvent::from(MousePdu {
            flags,
            number_of_wheel_rotation_units: wheel,
            x_position: 5,
            y_position: 6,
        })
    }

    #[test]
    fn a_press_lands_where_its_pdu_puts_it() {
        let basic = |flags| {
            MouseEvent::from(MousePdu {
                flags: PointerFlags::LEFT_BUTTON | flags,
                number_of_wheel_rotation_units: 0,
                x_position: 50,
                y_position: 60,
            })
        };
        let advanced = |flags| {
            let flags = A::BUTTON1 | flags;
            MouseEvent::from(ironrdp_ainput::MousePdu { time: 0, flags, x: 50, y: 60 })
        };
        for (what, press, release) in [
            ("basic", basic(PointerFlags::DOWN), basic(PointerFlags::empty())),
            ("advanced", advanced(A::DOWN), advanced(A::empty())),
        ] {
            let (mut input, mut feed) = Input::new(SyncOwner::default());
            input.mouse(MouseEvent::Move { x: 10, y: 10 });
            input.mouse(press);
            input.mouse(release);
            assert_eq!(
                sent(&mut feed),
                [
                    Event::Move(10, 10),
                    Event::Move(50, 60),
                    Event::Button(BTN_LEFT, true, Some((50, 60))),
                    Event::Button(BTN_LEFT, false, Some((50, 60)))
                ],
                "{what}"
            );
        }
    }

    #[test]
    fn a_relative_advanced_input_click_lands_at_the_pointer() {
        let (mut input, mut feed) = Input::new(SyncOwner::default());
        let left = |flags| {
            MouseEvent::from(ironrdp_ainput::MousePdu {
                time: 0,
                flags: A::REL | A::HAVE_REL | A::BUTTON1 | flags,
                x: -3,
                y: 0,
            })
        };
        input.mouse(MouseEvent::Move { x: 10, y: 10 });
        input.mouse(left(A::DOWN));
        input.mouse(left(A::empty()));
        assert_eq!(
            sent(&mut feed),
            [
                Event::Move(10, 10),
                Event::Button(BTN_LEFT, true, Some((10, 10))),
                Event::Button(BTN_LEFT, false, Some((10, 10)))
            ]
        );
    }

    #[test]
    fn the_middle_and_side_buttons_reach_the_session() {
        let (mut input, mut feed) = Input::new(SyncOwner::default());
        let middle = PointerFlags::MIDDLE_BUTTON_OR_WHEEL;
        input.mouse(pointer_pdu(middle | PointerFlags::DOWN, 0));
        input.mouse(pointer_pdu(middle, 0));
        let extended = |flags| MouseEvent::from(MouseXPdu { flags, x_position: 5, y_position: 6 });
        input.mouse(extended(PointerXFlags::BUTTON1 | PointerXFlags::DOWN));
        input.mouse(extended(PointerXFlags::BUTTON1));
        input.mouse(extended(PointerXFlags::BUTTON2 | PointerXFlags::DOWN));
        input.mouse(extended(PointerXFlags::BUTTON2));
        let advanced =
            |flags| MouseEvent::from(ironrdp_ainput::MousePdu { time: 0, flags, x: 5, y: 6 });
        input.mouse(advanced(A::XBUTTON1 | A::DOWN));
        input.mouse(advanced(A::XBUTTON1));
        input.mouse(advanced(A::XBUTTON2 | A::DOWN));
        input.mouse(advanced(A::XBUTTON2));
        let at = Some((5, 6));
        assert_eq!(
            sent(&mut feed),
            [
                Event::Move(5, 6),
                Event::Button(BTN_MIDDLE, true, at),
                Event::Button(BTN_MIDDLE, false, at),
                Event::Button(BTN_SIDE, true, at),
                Event::Button(BTN_SIDE, false, at),
                Event::Button(BTN_EXTRA, true, at),
                Event::Button(BTN_EXTRA, false, at),
                Event::Button(BTN_SIDE, true, at),
                Event::Button(BTN_SIDE, false, at),
                Event::Button(BTN_EXTRA, true, at),
                Event::Button(BTN_EXTRA, false, at),
            ]
        );
    }

    #[test]
    fn a_wheel_turn_scrolls_its_way_in_120ths() {
        for (what, flags, scroll) in [
            ("up", 0x0200 | 120, Event::Wheel(0, -120, None)),
            ("down", 0x0200 | 0x0100 | 0x88, Event::Wheel(0, 120, None)),
            ("right", 0x0400 | 120, Event::Wheel(120, 0, None)),
            ("left", 0x0400 | 0x0100 | 0x88, Event::Wheel(-120, 0, None)),
        ] {
            let (mut input, mut feed) = Input::new(SyncOwner::default());
            let bytes = [u16::to_le_bytes(flags), [0, 0], [0, 0]].concat();
            input.mouse(ironrdp_core::decode::<MousePdu>(&bytes).unwrap().into());
            assert_eq!(sent(&mut feed), [scroll], "{what}");
        }
    }

    #[test]
    fn pause_is_one_key() {
        let (mut input, mut feed) = Input::new(SyncOwner::default());
        let e1 = KeyboardFlags::EXTENDED1;
        let up = KeyboardFlags::RELEASE;
        for (code, flags) in
            [(0x1D_u8, e1), (0x45, KeyboardFlags::empty()), (0x1D, e1 | up), (0x45, up)]
        {
            input.keyboard(KeyboardEvent::from((code, flags)));
        }
        assert_eq!(sent(&mut feed), [Event::Key(119, true), Event::Key(119, false)]);
        input.keyboard(KeyboardEvent::from((0x45_u8, KeyboardFlags::empty())));
        assert_eq!(sent(&mut feed), [Event::Key(69, true)], "Num Lock alone");
    }

    #[test]
    fn advanced_input_wheel_fractions_add_up() {
        let (mut input, mut feed) = Input::new(SyncOwner::default());
        input.mouse(MouseEvent::Scroll { x: 0, y: -(1 << 15) });
        assert!(feed.events.try_recv().is_err(), "half a 120th sends nothing");
        input.mouse(MouseEvent::Scroll { x: 0, y: -(1 << 15) });
        assert_eq!(feed.events.try_recv(), Ok(Event::Wheel(0, 1, None)));
    }

    fn caps(on: bool) -> KeyboardEvent {
        let mut flags = SynchronizeFlags::empty();
        flags.set(SynchronizeFlags::CAPS_LOCK, on);
        KeyboardEvent::Synchronize(flags)
    }

    fn caps_sync(on: bool) -> Event {
        Event::Sync(Locks { caps: on, num: false })
    }

    #[test]
    fn a_second_viewers_sync_is_dropped() {
        let owner = SyncOwner::default();
        let (mut first, mut first_feed) = Input::new(owner.clone());
        let (mut second, mut second_feed) = Input::new(owner);
        first.keyboard(caps(true));
        second.keyboard(caps(false));
        first.keyboard(caps(false));
        assert_eq!(sent(&mut first_feed), vec![caps_sync(true), caps_sync(false)]);
        assert_eq!(sent(&mut second_feed), vec![]);
    }

    fn key(code: u8, pressed: bool) -> KeyboardEvent {
        match pressed {
            true => KeyboardEvent::Pressed { code, extended: false, extended1: false },
            false => KeyboardEvent::Released { code, extended: false, extended1: false },
        }
    }

    #[test]
    fn a_synchronize_lets_go_of_keys_but_not_after_caps_lock() {
        let owner = SyncOwner::default();
        let (mut other, _) = Input::new(owner.clone());
        other.keyboard(caps(false));
        let (mut input, mut feed) = Input::new(owner);
        input.mouse(MouseEvent::Button { x: 0, y: 0, button: MouseButton::Left, pressed: true });
        input.keyboard(key(0x38, true));
        sent(&mut feed);
        input.keyboard(caps(false));
        assert_eq!(sent(&mut feed), [Event::Key(56, false)]);

        input.keyboard(key(0x38, true));
        input.keyboard(key(0x3A, true));
        input.keyboard(key(0x3A, false));
        sent(&mut feed);
        input.keyboard(caps(true));
        assert_eq!(sent(&mut feed), [], "FreeRDP's own after Caps Lock");
        input.keyboard(caps(true));
        assert_eq!(sent(&mut feed), [Event::Key(56, false)]);
    }

    #[test]
    fn the_next_viewer_owns_sync_once_the_owner_leaves() {
        let owner = SyncOwner::default();
        let (mut first, _first_feed) = Input::new(owner.clone());
        let (mut second, mut second_feed) = Input::new(owner);
        first.keyboard(caps(true));
        drop(first);
        second.keyboard(caps(false));
        assert_eq!(sent(&mut second_feed), vec![caps_sync(false)]);
    }

    #[test]
    fn a_viewer_that_never_synced_leaves_the_claim_alone() {
        let owner = SyncOwner::default();
        let (mut first, mut first_feed) = Input::new(owner.clone());
        let (bystander, _bystander_feed) = Input::new(owner.clone());
        let (mut third, mut third_feed) = Input::new(owner);
        first.keyboard(caps(true));
        drop(bystander);
        third.keyboard(caps(false));
        first.keyboard(caps(false));
        assert_eq!(sent(&mut third_feed), vec![], "the first viewer still owns sync");
        assert_eq!(sent(&mut first_feed), vec![caps_sync(true), caps_sync(false)]);
    }

    #[test]
    fn dropping_the_handler_sends_releases_for_what_the_client_held() {
        let (mut input, mut feed) = Input::new(SyncOwner::default());
        input.keyboard(KeyboardEvent::Pressed { code: 0x38, extended: false, extended1: false });
        input.keyboard(KeyboardEvent::Pressed { code: 0x0F, extended: false, extended1: false });
        input.keyboard(KeyboardEvent::Released { code: 0x0F, extended: false, extended1: false });
        input.mouse(MouseEvent::Button { x: 0, y: 0, button: MouseButton::Left, pressed: true });
        drop(input);
        let mut sent = Vec::new();
        while let Ok(event) = feed.events.try_recv() {
            sent.push(event);
        }
        assert_eq!(
            sent,
            vec![
                Event::Key(56, true),
                Event::Key(15, true),
                Event::Key(15, false),
                Event::Move(0, 0),
                Event::Button(BTN_LEFT, true, Some((0, 0))),
                Event::Key(56, false),
                Event::Button(BTN_LEFT, false, Some((0, 0))),
            ]
        );
    }

    #[test]
    fn a_key_repeat_sends_one_press() {
        let (mut input, mut feed) = Input::new(SyncOwner::default());
        for _ in 0..3 {
            input.keyboard(KeyboardEvent::Pressed {
                code: 0x1E,
                extended: false,
                extended1: false,
            });
        }
        assert_eq!(feed.events.try_recv(), Ok(Event::Key(30, true)));
        assert!(feed.events.try_recv().is_err());
    }

    #[test]
    fn a_unicode_client_types_each_press_and_leaves_no_letter_down() {
        use KeyboardEvent::{UnicodePressed as Down, UnicodeReleased as Up};
        let left = |pressed| match pressed {
            true => KeyboardEvent::Pressed { code: 0x4B, extended: true, extended1: false },
            false => KeyboardEvent::Released { code: 0x4B, extended: true, extended1: false },
        };
        let (ctrl, c, w) = (0x1D, 0x2E, 0x11);
        for (what, events, expected) in [
            (
                "an emoji in two units",
                vec![Down(0xD83D), Up(0xD83D), Down(0xDE00), Up(0xDE00)],
                vec![Event::Keysym(0x0101_F600)],
            ),
            (
                "Shift or the layout changed before the release",
                vec![Down(0xC1), Up(0xE1), Down(0xC1), Up(0x444)],
                vec![Event::Keysym(0xC1), Event::Keysym(0xC1)],
            ),
            (
                "a held key",
                vec![Down(0x61), Down(0x61), Up(0x61)],
                vec![Event::Keysym(0x61), Event::Keysym(0x61)],
            ),
            (
                "Ctrl let go first, the letter's release as text",
                vec![key(ctrl, true), key(c, true), key(ctrl, false), Up(0x63)],
                vec![
                    Event::Key(29, true),
                    Event::Key(46, true),
                    Event::Key(29, false),
                    Event::Key(46, false),
                ],
            ),
            (
                "Ctrl let go first, no release of the letter, the next one typed",
                vec![key(ctrl, true), key(c, true), key(ctrl, false), Down(0x61)],
                vec![
                    Event::Key(29, true),
                    Event::Key(46, true),
                    Event::Key(29, false),
                    Event::Key(46, false),
                    Event::Keysym(0x61),
                ],
            ),
            (
                "the same after a typed letter",
                vec![Down(0x61), key(ctrl, true), key(c, true), key(ctrl, false)],
                vec![
                    Event::Keysym(0x61),
                    Event::Key(29, true),
                    Event::Key(46, true),
                    Event::Key(29, false),
                    Event::Key(46, false),
                ],
            ),
            (
                "Ctrl and an arrow stay down while a letter is typed",
                vec![key(ctrl, true), left(true), Down(0x61), Up(0x61), left(false)],
                vec![
                    Event::Key(29, true),
                    Event::Key(105, true),
                    Event::Keysym(0x61),
                    Event::Key(105, false),
                ],
            ),
            (
                "a client that sends keys only holds W past Ctrl",
                vec![key(w, true), key(ctrl, true), key(ctrl, false)],
                vec![Event::Key(17, true), Event::Key(29, true), Event::Key(29, false)],
            ),
        ] {
            let (mut input, mut feed) = Input::new(SyncOwner::default());
            events.into_iter().for_each(|e| input.keyboard(e));
            assert_eq!(sent(&mut feed), expected, "{what}");
        }
    }

    #[test]
    fn the_pointer_where_the_client_put_it_is_an_echo() {
        let t = Instant::now();
        let mut moves = Moves::default();
        moves.moved((100, 100), t);
        assert!(moves.is_echo((100, 100), t + Duration::from_secs(5)));
        assert!(moves.is_echo((101, 99), t + Duration::from_secs(5)), "a pixel of rounding");
        moves.moved((20, 20), t + Duration::from_millis(8));
        moves.moved((30, 30), t + Duration::from_millis(16));
        let lagging = moves.is_echo((100, 100), t + Duration::from_millis(60));
        assert!(lagging, "where it was a moment ago");
    }

    #[test]
    fn a_warp_away_from_the_client_is_sent() {
        let t = Instant::now();
        let mut moves = Moves::default();
        assert!(!moves.is_echo((0, 0), t));
        moves.moved((10, 10), t);
        assert!(
            moves.is_echo((500, 500), t + Duration::from_millis(5)),
            "within a frame of a client move"
        );
        assert!(!moves.is_echo((500, 500), t + Duration::from_millis(60)));
        moves.sent();
        assert!(
            !moves.is_echo((10, 10), t + Duration::from_secs(1)),
            "after a sent position, a warp back to the old spot is sent too"
        );
    }

    #[test]
    fn input_on_the_second_monitor_lands_on_the_second_screen() {
        let screen = |x, w, h| ScreenRect { position: (x, 0), logical: (w, h), pixels: (w, h) };
        let monitor = |left, right, bottom, flags| Monitor { left, top: 0, right, bottom, flags };
        let layout = Layout::new(
            &[screen(0, 1920, 1200), screen(1920, 1920, 1080)],
            &[
                monitor(0, 2559, 1439, MonitorFlags::PRIMARY),
                monitor(2560, 4479, 1079, MonitorFlags::empty()),
            ],
        );
        let regions = [
            Region { x: 0, y: 0, width: 1920, height: 1200 },
            Region { x: 1920, y: 0, width: 1920, height: 1080 },
        ];
        let region = |screen: usize| regions[screen];
        assert_eq!(to_logical(&layout, (2560 + 960, 540), region), Some((2880.0, 540.0)));
        assert_eq!(
            to_logical(&layout, (128 + 1152, 720), region),
            Some((960.0, 600.0)),
            "the primary monitor shows the first screen, scaled"
        );
        assert_eq!(to_logical(&layout, (10, 10), region), None, "a letterbox bar");
        assert_eq!(to_logical(&layout, (3000, 1200), region), None, "below the second monitor");
    }

    /// The session's end of an EIS socket, telling `heard` what input reaches it until it closes.
    async fn session(socket: UnixStream, heard: UnboundedSender<Event>) {
        let context = eis::Context::new(socket.try_clone().unwrap()).unwrap();
        let watched = tokio::net::UnixStream::from_std(socket).unwrap();
        let mut handshaker = EisHandshaker::new(&context, 1);
        let mut requests: Option<EisRequestConverter> = None;
        loop {
            watched.readable().await.unwrap();
            let read = watched.try_io(Interest::READABLE, || match context.read() {
                Ok(0) => Err(ErrorKind::WouldBlock.into()),
                read => read,
            });
            if read.is_err_and(|e| e.kind() != ErrorKind::WouldBlock) {
                return;
            }
            while let Some(PendingRequestResult::Request(request)) = context.pending_request() {
                let Some(requests) = &mut requests else {
                    if let Some(resp) = handshaker.handle_request(request).unwrap() {
                        let all = DeviceCapability::Keyboard
                            | DeviceCapability::PointerAbsolute
                            | DeviceCapability::Button
                            | DeviceCapability::Scroll;
                        let converter = EisRequestConverter::new(&context, resp, 1);
                        let _ = converter.handle().add_seat(None, all);
                        requests = Some(converter);
                    }
                    continue;
                };
                requests.handle_request(request).unwrap();
                while let Some(request) = requests.next_request() {
                    let event = match request {
                        EisRequest::Bind(b) => {
                            let kind = eis::device::DeviceType::Virtual;
                            b.seat.add_device(None, kind, b.capabilities, |_| {}).resumed();
                            continue;
                        }
                        EisRequest::PointerMotionAbsolute(m) => {
                            Event::Move(m.dx_absolute as u16, m.dy_absolute as u16)
                        }
                        EisRequest::Button(b) => {
                            let pressed = b.state == eis::button::ButtonState::Press;
                            Event::Button(b.button, pressed, None)
                        }
                        EisRequest::ScrollDiscrete(s) => {
                            Event::Wheel(s.discrete_dx, s.discrete_dy, None)
                        }
                        _ => continue,
                    };
                    let _ = heard.send(event);
                }
            }
            let _ = context.flush();
        }
    }

    /// A grant of a [`session`] that shares `screens`.
    fn granted(screens: &[ScreenRect], heard: &UnboundedSender<Event>) -> Arc<Grant> {
        let (ours, theirs) = UnixStream::pair().unwrap();
        tokio::task::spawn_local(session(ours, heard.clone()));
        let mut grant = crate::portal::tests::grant();
        grant.eis_fd = theirs.into();
        grant.screens = (screens.iter())
            .map(|s| Screen { position: s.position, ..screen(s.logical, false) })
            .collect();
        Arc::new(grant)
    }

    #[tokio::test]
    async fn a_press_or_a_wheel_turn_beside_the_screens_reaches_no_window() {
        let shared = [ScreenRect { position: (0, 0), logical: (640, 480), pixels: (640, 480) }];
        let monitor = |left, flags| Monitor { left, top: 0, right: left + 639, bottom: 479, flags };
        let client = [monitor(0, MonitorFlags::PRIMARY), monitor(640, MonitorFlags::empty())];
        let desk = Arc::new(Mutex::new(Desk::new(shared.to_vec(), &client, Pairing::ByPlace)));
        let (mut input, feed) = Input::new(SyncOwner::default());
        let left = |x, pressed| MouseEvent::Button { x, y: 5, button: MouseButton::Left, pressed };
        LocalSet::new()
            .run_until(async {
                let (tx, mut heard) = unbounded_channel();
                let grant = watch::channel(granted(&shared, &tx)).1;
                drop(tx);
                tokio::task::spawn_local(serve(grant, feed.events, desk));
                input.mouse(MouseEvent::Move { x: 630, y: 5 });
                assert_eq!(heard.recv().await, Some(Event::Move(630, 5)));

                input.mouse(left(700, true));
                input.mouse(left(700, false));
                input.mouse(MouseEvent::VerticalScroll { value: -120 });
                input.mouse(left(20, true));
                input.mouse(MouseEvent::Move { x: 700, y: 5 });
                input.mouse(left(700, false));
                feed.moves.lock().unwrap().sent();
                input.mouse(MouseEvent::VerticalScroll { value: 120 });
                drop(input);
                let mut rest = Vec::new();
                while let Some(event) = heard.recv().await {
                    rest.push(event);
                }
                assert_eq!(
                    rest,
                    [
                        // The session passes no release of a button that is not down.
                        Event::Button(BTN_LEFT, false, None),
                        Event::Move(20, 5),
                        Event::Button(BTN_LEFT, true, None),
                        Event::Button(BTN_LEFT, false, None),
                        // The session moved its pointer itself.
                        Event::Wheel(0, -120, None),
                    ]
                );
            })
            .await;
    }

    #[tokio::test]
    async fn a_move_that_waits_with_a_new_grant_lands_on_the_new_screen() {
        let side = 64;
        let row = |n| -> Vec<ScreenRect> {
            let size = (side as u32, side as u32);
            let at = |i| ScreenRect { position: (i * side, 0), logical: size, pixels: size };
            (0..n).map(at).collect()
        };
        let desk = Arc::new(Mutex::new(Desk::new(row(1), &[], Pairing::ByPlace)));
        let (mut input, feed) = Input::new(SyncOwner::default());
        LocalSet::new()
            .run_until(async {
                let (tx, mut heard) = unbounded_channel();
                let (grants, grant) = watch::channel(granted(&row(1), &tx));
                let plugged = async {
                    // Each round is one more chance for the move to go first.
                    for n in 1..=16 {
                        let newest = ((n - 1) * side) as u16;
                        input.mouse(MouseEvent::Move { x: newest, y: 5 });
                        assert_eq!(heard.recv().await, Some(Event::Move(newest, 5)));
                        desk.lock().unwrap().set_screens(row(n + 1));
                        grants.send_replace(granted(&row(n + 1), &tx));
                    }
                };
                tokio::select! {
                    () = serve(grant, feed.events, desk.clone()) => panic!("input ended"),
                    () = plugged => {}
                }
            })
            .await;
    }
}
