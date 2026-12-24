//! Input methods (fcitx5, ibus) through input-method-v2, relayed by Smithay to the text-input-v3 of the focused client,
//! and virtual-keyboard-v1. One input method at a time; Reprise draws the candidate popup and splits the keyboard grab (`SplitGrab`).
//!
//! The focused client's text inputs are entered with no input method too: they report their caret, and Reprise composes
//! dead keys and the Compose key for them ([`State::compose_client_key`]), as GTK 4 leaves that to the compositor.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        input::{Event, InputEvent, KeyState, KeyboardKeyEvent, Keycode},
        renderer::utils::with_renderer_surface_state,
    },
    desktop::{PopupKeyboardGrab, utils::bbox_from_surface_tree},
    input::{
        SeatHandler,
        keyboard::{
            GrabStartData as KeyboardGrabStartData, KeyboardGrab, KeyboardInnerHandle,
            KeyboardSource, KeymapFile, ModifiersState, SerializedMods,
        },
    },
    reexports::{
        wayland_protocols::wp::text_input::zv3::server::{
            zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
            zwp_text_input_v3::{self, ZwpTextInputV3},
        },
        wayland_protocols_misc::{
            zwp_input_method_v2::server::{
                zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2,
                zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
                zwp_input_method_v2::ZwpInputMethodV2,
                zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
            },
            zwp_virtual_keyboard_v1::server::{
                zwp_virtual_keyboard_manager_v1::{self, ZwpVirtualKeyboardManagerV1},
                zwp_virtual_keyboard_v1::{self, ZwpVirtualKeyboardV1},
            },
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, ResourceData,
            backend::{
                ClientId, Handle, ObjectData, ObjectId,
                protocol::{Argument, Message},
            },
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Rectangle, SERIAL_COUNTER, Serial},
    wayland::{
        Dispatch2, GlobalData, GlobalDispatch2,
        compositor::add_destruction_hook,
        input_method::{
            InputMethodHandle, InputMethodHandler, InputMethodKeyboardGrab, InputMethodSeat,
            PopupSurface,
        },
        text_input::{TextInputActivation, TextInputSeat},
        virtual_keyboard::{
            VirtualKeyboardBackend, VirtualKeyboardDevice, VirtualKeyboardHandler,
            VirtualKeyboardSpecialEvent,
        },
    },
};

use reprisescene::SurfaceId;
use smithay::reexports::{
    calloop::timer::{TimeoutAction, Timer},
    wayland_server::protocol::wl_keyboard,
};

use crate::{
    compose::Compose,
    compositor::State,
    inputproto::{AppSession, InputSource},
    raster::Rect,
};

pub struct Ime {
    popup: Option<ImePopup>,
    pub field: crate::imefield::FieldIme,
    pub drawn: Option<crate::imefield::DrawnField>,
    pub im: Option<ZwpInputMethodV2>,
    grab: Option<InputMethodKeyboardGrab>,
    grab_object: Option<ZwpInputMethodKeyboardGrabV2>,
    parked: Option<Parked>,
    heard: HeardMods,
    cursors: HashMap<ObjectId, TiState>,
    pub vk: VkKeymap,
    vk_key: bool,
    /// The focused client's compose sequence, from its first composed-for press.
    compose: Option<Compose>,
    /// The compose sequence of Reprise's own field with the keyboard, and that field.
    pub own_compose: Option<(crate::imefield::OwnField, Compose)>,
}

struct ImePopup {
    surface: WlSurface,
    role: ZwpInputPopupSurfaceV2,
    popup: Option<PopupSurface>,
    node: SurfaceId,
    sent: Option<Rect>,
}

impl Ime {
    pub fn new(dh: &DisplayHandle, seat: &smithay::input::Seat<State>) -> Ime {
        // Smithay tells a second input method it is unavailable and keeps it
        // inert, so no client sees the global while one is bound.
        let bound = seat.input_method().clone();
        dh.create_global::<State, ZwpInputMethodManagerV2, _>(
            1,
            crate::imefield::TapGlobal {
                filter: Box::new(move |client| {
                    !bound.has_instance()
                        && crate::sandbox::client_may_see(client, "zwp_input_method_manager_v2")
                }),
                tap: |inner| Arc::new(crate::imefield::ImMaker { inner }),
            },
        );
        dh.create_global::<State, ZwpTextInputManagerV3, _>(
            1,
            crate::imefield::TapGlobal {
                filter: Box::new(|_| true),
                tap: |inner| Arc::new(TiMaker { inner }),
            },
        );
        seat.text_input().set_compositor_input_method(true);
        dh.create_global::<State, ZwpVirtualKeyboardManagerV1, _>(
            1,
            VkGlobal {
                filter: Box::new(crate::sandbox::filter("zwp_virtual_keyboard_manager_v1")),
            },
        );
        Ime {
            popup: None,
            field: Default::default(),
            drawn: None,
            im: None,
            grab: None,
            grab_object: None,
            parked: None,
            heard: HeardMods::default(),
            cursors: HashMap::new(),
            vk: VkKeymap::default(),
            vk_key: false,
            compose: None,
            own_compose: None,
        }
    }
}

#[derive(Default)]
pub struct VkKeymap {
    active: Option<KeymapFile>,
    own: Option<(KeymapFile, crate::keyboard::XkbMask)>,
    sources: HashMap<VirtualKeyboardDevice, KeyboardSource>,
    echoed: HashSet<(VirtualKeyboardDevice, Keycode)>,
    /// Echoed presses a consent prompt refused, whose releases stay away too.
    refused: HashSet<(VirtualKeyboardDevice, Keycode)>,
    /// Keys whose last press into the input method's grab was an app's RemoteDesktop session's:
    /// the input method's echo of one is that app's input. A record goes when another source
    /// presses the key into the grab, or with the echo's release once the app has let go.
    app_keys: HashMap<Keycode, AppKey>,
    /// The input method client the app's keys went to; only its virtual keyboards echo them.
    app_im: Option<ClientId>,
    /// The last press into the grab was an app's: until another source's press goes in, or the
    /// input method is deactivated after answering, keys and text from `app_im` are the app's.
    app_turn: bool,
    /// The one session every press of the turn came from; None once two sessions pressed, whose
    /// text may do what neither's may.
    turn_session: Option<AppSession>,
    /// `app_im` sent a key or text during the turn.
    app_answered: bool,
    mods: HashMap<VirtualKeyboardDevice, VkMods>,
}

/// A key an app's `session` pressed into the input method's grab. While it is `held`, the input
/// method's releases and presses of it (a key repeat) stay the app's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AppKey {
    session: Option<AppSession>,
    held: bool,
}

#[cfg(test)]
impl VkKeymap {
    pub(crate) fn refused_echoes(&self) -> usize {
        self.refused.len()
    }

    pub(crate) fn app_turn(&self) -> bool {
        self.app_turn
    }
}

/// The modifier bits a virtual keyboard turned on in the seat's own mask and still holds,
/// so they go with it and the ones the seat had already stay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct VkMods {
    depressed: u32,
    latched: u32,
    locked: u32,
}

impl VkMods {
    fn claim(
        &mut self,
        before: &crate::keyboard::XkbMask,
        depressed: u32,
        latched: u32,
        locked: u32,
    ) {
        self.depressed = (self.depressed | (depressed & !before.depressed)) & depressed;
        self.latched = (self.latched | (latched & !before.latched)) & latched;
        self.locked = (self.locked | (locked & !before.locked)) & locked;
    }

    fn release(&self, mask: &mut crate::keyboard::XkbMask) {
        mask.depressed &= !self.depressed;
        mask.latched &= !self.latched;
        mask.locked &= !self.locked;
    }
}

impl VkKeymap {
    /// Whether a virtual keyboard's keymap stands in for the seat's own.
    pub fn foreign(&self) -> bool {
        self.active.is_some()
    }

    pub fn forget_keymap(&mut self) {
        self.active = None;
        self.own = None;
    }

    /// Whether text input method client `client` sends now answers an app's key
    /// ([`VkKeymap::app_turn`]).
    pub fn text_answers_app(&mut self, client: &ClientId) -> bool {
        let answers = self.app_turn && self.app_im.as_ref() == Some(client);
        self.app_answered |= answers;
        answers
    }

    /// The session whose keys that text answers.
    pub fn turn_session(&self) -> Option<AppSession> {
        self.turn_session
    }

    /// The input method was deactivated (Smithay or Reprise's field sent `deactivate` and
    /// `done`): a turn it answered ends.
    pub fn im_deactivated(&mut self) {
        if std::mem::take(&mut self.app_answered) {
            self.app_turn = false;
        }
    }
}

impl TextInputActivation for State {
    /// With no client hearing the keys Smithay deactivates the input method when
    /// any client's last text input goes, under Reprise's own field too: the
    /// field activates again on the next turn.
    fn deactivated(&mut self) {
        let unfocused = self.client_hearing_keys().is_none();
        // With no client hearing the keys, any client's text input going deactivates it.
        if !unfocused {
            self.ime.vk.im_deactivated();
        }
        if unfocused && self.ime.field.active() {
            self.ime.field.forget();
        }
    }
}

impl VirtualKeyboardHandler for State {
    /// A key is routed as the seat's keys are (`State::route_key`), under
    /// the device's keymap and past the input method's grab; modifiers go
    /// on the xkb state as the device set them. A key the seat already
    /// holds is the input method's echo of it and goes through the consent
    /// prompts' checks to the client alone and not through the seat: the
    /// seat would absorb a second press of it, and the input method's grab
    /// would then miss its release. A key an app's session pressed into the
    /// grab ([`VkKeymap::app_keys`]) comes back from that input method as the
    /// app's input either way.
    fn process_virtual_keyboard_event(&mut self, event: InputEvent<VirtualKeyboardBackend>) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        match event {
            InputEvent::Keyboard { event } => {
                let device = event.device();
                let (code, key_state) = (event.key_code(), event.state());
                crate::idle::key_activity(self, code, key_state == KeyState::Pressed);
                let (serial, time) = (SERIAL_COUNTER.next_serial(), Event::time(&event));
                let echo = (device.clone(), code);
                let held = keyboard.pressed_keys().contains(&code);
                let from_im = (device.client()).is_some_and(|c| self.ime.vk.app_im == Some(c.id()));
                let mut app = (self.ime.vk.app_keys.get(&code).copied()).filter(|_| from_im);
                // The app let go of the key after the grab ended, so the grab never saw it.
                if let Some(k) = app.as_mut().filter(|k| k.held && !held) {
                    k.held = false;
                    self.ime.vk.app_keys.insert(code, *k);
                }
                // An input method may swallow the release of a key it echoed:
                // the next press of that key is an echo all the same.
                let echoed = if key_state == KeyState::Pressed {
                    if held {
                        self.ime.vk.echoed.insert(echo.clone());
                    } else {
                        self.ime.vk.echoed.remove(&echo);
                        self.ime.vk.refused.remove(&echo);
                    }
                    held
                } else {
                    self.ime.vk.echoed.remove(&echo)
                };
                self.ime.vk_key = true;
                let as_app = (app.map(|k| k.session))
                    .or((from_im && self.ime.vk.app_turn).then_some(self.ime.vk.turn_session));
                self.ime.vk.app_answered |= from_im && self.ime.vk.app_turn;
                if echoed {
                    let pressed = key_state == KeyState::Pressed;
                    let route = crate::keyroute::KeyRoute::Client;
                    let refused = self.as_app_if(as_app, |s| {
                        s.consent_refuses_key(&route, code.raw(), pressed)
                    });
                    let refused = match pressed {
                        true if refused => {
                            self.ime.vk.refused.insert(echo);
                            true
                        }
                        // A refused press whose release the input method swallowed leaves
                        // its entry, which would swallow this press's release.
                        true => {
                            self.ime.vk.refused.remove(&echo);
                            false
                        }
                        false => self.ime.vk.refused.remove(&echo),
                    };
                    // The press of a modifier went to the grab alone, so
                    // the client gets the seat's modifiers with the key.
                    if !refused {
                        keyboard.input_forward(self, code, key_state, serial, time, true);
                    }
                } else {
                    self.vk_keymap(&device);
                    let device_source = *self
                        .ime
                        .vk
                        .sources
                        .entry(device)
                        .or_insert_with(KeyboardSource::new_auxiliary);
                    let pressed = key_state == KeyState::Pressed;
                    self.as_app_if(as_app, |s| s.route_key(code, pressed, time, device_source));
                }
                if key_state == KeyState::Released && app.is_some_and(|k| !k.held) {
                    self.ime.vk.app_keys.remove(&code);
                }
                self.ime.vk_key = false;
            }
            InputEvent::DeviceRemoved { device } => {
                if let Some(source) = self.ime.vk.sources.remove(&device) {
                    keyboard.release_source(self, source);
                }
                self.ime.vk.echoed.retain(|(d, _)| *d != device);
                self.ime.vk.refused.retain(|(d, _)| *d != device);
                if let Some(owned) = self.ime.vk.mods.remove(&device) {
                    self.vk_release_mods(owned);
                }
            }
            InputEvent::Special(VirtualKeyboardSpecialEvent::Modifiers {
                device,
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            }) => {
                self.vk_keymap(&device);
                let before = self
                    .ime
                    .vk
                    .active
                    .is_none()
                    .then(|| self.xkb_mask())
                    .flatten();
                let mods_before = keyboard.modifier_state();
                let from_im = (self.ime.im.as_ref())
                    .is_some_and(|im| im.client().is_some_and(|c| Some(c) == device.client()));
                match before {
                    // The input method echoes the group its grab heard before the seat's switch.
                    Some((now, _)) if from_im => self.set_xkb_mask(crate::keyboard::XkbMask {
                        depressed: mods_depressed,
                        latched: mods_latched,
                        locked: mods_locked,
                        ..now
                    }),
                    _ => keyboard.with_xkb_state(self, |mut ctx| {
                        ctx.set_modifier_mask(mods_depressed, mods_latched, mods_locked, group)
                    }),
                }
                // The seat's key changed the state on its way to the grab, so Smithay
                // saw no change; the window still hears the mask (a swallowed Shift release).
                if keyboard.modifier_state() == mods_before {
                    keyboard.advertise_modifier_state(self);
                }
                if let Some((before, _)) = before {
                    let owned = self.ime.vk.mods.entry(device).or_default();
                    owned.claim(&before, mods_depressed, mods_latched, mods_locked);
                }
            }
            _ => {}
        }
    }
}

impl State {
    fn vk_keymap(&mut self, device: &VirtualKeyboardDevice) {
        let Some(keymap) = device.keymap() else {
            self.vk_restore();
            return;
        };
        if self.ime.vk.active.as_ref().map(KeymapFile::id) == Some(keymap.id()) {
            return;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        if self.ime.vk.own.is_none() {
            let Some((mask, _)) = self.xkb_mask() else {
                return;
            };
            self.ime.vk.own = Some((keyboard.keymap_file(), mask));
        }
        if let Some((own, _)) = &self.ime.vk.own
            && own.id() == keymap.id()
        {
            self.vk_restore();
            return;
        }
        match keyboard.set_keymap_from_keymap_file(self, keymap.clone()) {
            Ok(()) => self.ime.vk.active = Some(keymap),
            Err(e) => log::warn!("virtual keyboard: could not compile its keymap: {e:?}"),
        }
    }

    /// Take a gone virtual keyboard's bits out of the seat's own mask, the one
    /// set aside while another keyboard's keymap is in force.
    fn vk_release_mods(&mut self, owned: VkMods) {
        if owned == VkMods::default() {
            return;
        }
        if let Some((_, mask)) = self.ime.vk.own.as_mut() {
            owned.release(mask);
            return;
        }
        let Some((mut mask, _)) = self.xkb_mask() else {
            return;
        };
        owned.release(&mut mask);
        self.set_xkb_mask(mask);
        self.sync_aids();
    }

    /// Run `f` as the input of the app's session `app` gives, when it is an app's.
    fn as_app_if<R>(
        &mut self,
        app: Option<Option<AppSession>>,
        f: impl FnOnce(&mut State) -> R,
    ) -> R {
        match app {
            Some(session) => self.with_session(InputSource::App, session, f),
            None => f(self),
        }
    }

    /// Let go of every key and modifier the virtual keyboards hold, before the lock or an input
    /// capture shuts their requests out and with them the releases.
    pub fn vk_release_held(&mut self) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        for (_, source) in std::mem::take(&mut self.ime.vk.sources) {
            keyboard.release_source(self, source);
        }
        self.ime.vk.echoed.clear();
        self.ime.vk.refused.clear();
        for (_, owned) in std::mem::take(&mut self.ime.vk.mods) {
            self.vk_release_mods(owned);
        }
    }

    pub fn vk_restore(&mut self) {
        let Some((own, mask)) = self.ime.vk.own.take() else {
            return;
        };
        if self.ime.vk.active.take().is_none() {
            return;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        if let Err(e) = keyboard.set_keymap_from_keymap_file(self, own) {
            log::warn!("virtual keyboard: could not restore the keymap: {e:?}");
            return;
        }
        self.set_xkb_mask(mask);
    }
}

fn keys_shut(state: &State) -> bool {
    state.desktop_locked() || state.inputproto.gated()
}

fn vk_request_passes(opcode: u16, shut: bool) -> bool {
    !shut
        || !matches!(
            opcode,
            zwp_virtual_keyboard_v1::REQ_KEY_OPCODE | zwp_virtual_keyboard_v1::REQ_MODIFIERS_OPCODE
        )
}

pub struct VkGlobal {
    filter: Box<dyn Fn(&Client) -> bool + Send + Sync>,
}

pub struct VkManager;

pub struct VkRefused;

impl GlobalDispatch2<ZwpVirtualKeyboardManagerV1, State> for VkGlobal {
    fn bind(
        &self,
        _state: &mut State,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<ZwpVirtualKeyboardManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        // Smithay's dispatch wants the manager's data as wayland-server
        // makes it, which only an object it inits holds: a stand-in made
        // for the client lends its data and goes.
        let Ok(stand_in) =
            client.create_resource::<ZwpVirtualKeyboardManagerV1, _, State>(dh, 1, VkManager)
        else {
            data_init.init(resource, VkManager);
            return;
        };
        let handle = dh.backend_handle();
        let inner = handle.get_object_data::<State>(stand_in.id());
        let _ = handle.destroy_object::<State>(&stand_in.id());
        match inner {
            Ok(inner) => data_init.custom_init(resource, Arc::new(VkMaker { inner })),
            Err(_) => data_init.init(resource, VkManager),
        };
    }

    fn can_view(&self, client: &Client) -> bool {
        (self.filter)(client)
    }
}

impl Dispatch2<ZwpVirtualKeyboardManagerV1, State> for VkManager {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        resource: &ZwpVirtualKeyboardManagerV1,
        request: zwp_virtual_keyboard_manager_v1::Request,
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            zwp_virtual_keyboard_manager_v1::Request::CreateVirtualKeyboard { id, .. }
                if keys_shut(state) =>
            {
                log::debug!("virtual keyboard refused under the lock or a capture");
                data_init.init(id, VkRefused);
            }
            request => {
                Dispatch2::request(&GlobalData, state, client, resource, request, dh, data_init)
            }
        }
    }
}

impl Dispatch2<ZwpVirtualKeyboardV1, State> for VkRefused {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &ZwpVirtualKeyboardV1,
        _request: zwp_virtual_keyboard_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }
}

struct VkMaker {
    inner: Arc<dyn ObjectData<State>>,
}

impl ObjectData<State> for VkMaker {
    fn request(
        self: Arc<Self>,
        handle: &Handle,
        data: &mut State,
        client_id: ClientId,
        msg: Message<ObjectId, std::os::fd::OwnedFd>,
    ) -> Option<Arc<dyn ObjectData<State>>> {
        let inner = self.inner.clone();
        let made = forward(self, inner, handle, data, client_id, msg)?;
        if made.is::<ResourceData<ZwpVirtualKeyboardV1, VkRefused>>() {
            return Some(made);
        }
        Some(Arc::new(VkGuard {
            inner: made,
            passes: vk_passes,
            divert: vk_divert,
        }))
    }

    fn destroyed(
        self: Arc<Self>,
        handle: &Handle,
        data: &mut State,
        client_id: ClientId,
        object_id: ObjectId,
    ) {
        self.inner
            .clone()
            .destroyed(handle, data, client_id, object_id);
    }
}

/// A virtual keyboard Smithay made, wrapped so its keys are dropped while the keys are shut.
/// Smithay's dispatch reads the object's data back as its own
/// `ResourceData`, so a request that passes goes on with that data put
/// back on the object, and the guard returns after it.
struct VkGuard<D> {
    inner: Arc<dyn ObjectData<D>>,
    passes: fn(&D, u16) -> bool,
    divert: fn(&mut D, &Message<ObjectId, std::os::fd::OwnedFd>) -> bool,
}

impl<D: 'static> ObjectData<D> for VkGuard<D> {
    fn request(
        self: Arc<Self>,
        handle: &Handle,
        data: &mut D,
        client_id: ClientId,
        msg: Message<ObjectId, std::os::fd::OwnedFd>,
    ) -> Option<Arc<dyn ObjectData<D>>> {
        if !(self.passes)(data, msg.opcode) || (self.divert)(data, &msg) {
            return None;
        }
        let msg = if msg.opcode == zwp_virtual_keyboard_v1::REQ_KEYMAP_OPCODE {
            let id = msg.sender_id.clone();
            match copy_keymap(msg) {
                Some(msg) => msg,
                None => {
                    handle.post_error(
                        id,
                        zwp_virtual_keyboard_v1::Error::NoKeymap as u32,
                        c"the keymap cannot be read".into(),
                    );
                    return None;
                }
            }
        } else {
            msg
        };
        let inner = self.inner.clone();
        forward(self, inner, handle, data, client_id, msg)
    }

    fn destroyed(
        self: Arc<Self>,
        handle: &Handle,
        data: &mut D,
        client_id: ClientId,
        object_id: ObjectId,
    ) {
        self.inner
            .clone()
            .destroyed(handle, data, client_id, object_id);
    }
}

const MAX_VK_KEYMAP: u32 = 4 << 20;

/// A keymap request (`format`, `fd`, `size`) with the file swapped for a
/// sealed memfd of the bytes it holds, `size` cut to match. Smithay maps
/// the client's file for the size the client gives: a size past the
/// file's end, or a file shrunk meanwhile, faulted the compositor. None
/// for a file that cannot be read without blocking or a size past
/// [`MAX_VK_KEYMAP`].
fn copy_keymap(
    mut msg: Message<ObjectId, std::os::fd::OwnedFd>,
) -> Option<Message<ObjectId, std::os::fd::OwnedFd>> {
    let [Argument::Uint(_), Argument::Fd(fd), Argument::Uint(size)] = &mut msg.args[..] else {
        return None;
    };
    if *size > MAX_VK_KEYMAP {
        return None;
    }
    let bytes = read_head(fd, *size as usize)?;
    *fd = crate::eis::sealed_memfd(&bytes)?;
    *size = bytes.len() as u32;
    Some(msg)
}

/// Up to `len` bytes from the start of `fd`, fewer when the file is
/// shorter. Positioned reads: a pipe or a socket fails at once rather than
/// block.
fn read_head(fd: &std::os::fd::OwnedFd, len: usize) -> Option<Vec<u8>> {
    use std::os::unix::fs::FileExt;
    let file = std::fs::File::from(fd.try_clone().ok()?);
    let mut buf = vec![0; len];
    let mut got = 0;
    while got < len {
        match file.read_at(&mut buf[got..], got as u64) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    buf.truncate(got);
    Some(buf)
}

pub(crate) fn forward<D: 'static>(
    wrapper: Arc<dyn ObjectData<D>>,
    inner: Arc<dyn ObjectData<D>>,
    handle: &Handle,
    data: &mut D,
    client_id: ClientId,
    msg: Message<ObjectId, std::os::fd::OwnedFd>,
) -> Option<Arc<dyn ObjectData<D>>> {
    let id = msg.sender_id.clone();
    let _ = handle.set_object_data::<D>(id.clone(), inner.clone());
    let ret = inner.request(handle, data, client_id, msg);
    let _ = handle.set_object_data::<D>(id, wrapper);
    ret
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TiState {
    enabled: bool,
    cursor: Option<Rect>,
    /// The field takes a password or a PIN, or hides what is typed. A client may leave it unsaid
    /// for the next such field, so turning the text input off and on keeps it.
    secret: bool,
    pending_enable: Option<bool>,
    pending_cursor: Option<Rect>,
    pending_secret: Option<bool>,
}

impl TiState {
    /// Takes in a request; true for a commit that turns the field on or off.
    fn take(&mut self, opcode: u16, ints: &[i32]) -> bool {
        let turned =
            opcode == zwp_text_input_v3::REQ_COMMIT_OPCODE && self.pending_enable.is_some();
        match opcode {
            zwp_text_input_v3::REQ_ENABLE_OPCODE => {
                self.pending_enable = Some(true);
                self.pending_cursor = None;
            }
            zwp_text_input_v3::REQ_DISABLE_OPCODE => self.pending_enable = Some(false),
            zwp_text_input_v3::REQ_SET_CURSOR_RECTANGLE_OPCODE => {
                if let [x, y, w, h] = *ints {
                    self.pending_cursor = Some(Rect::new(x, y, w, h));
                }
            }
            zwp_text_input_v3::REQ_SET_CONTENT_TYPE_OPCODE => {
                if let [hint, purpose] = *ints {
                    self.pending_secret = Some(hides_text(hint as u32, purpose as u32));
                }
            }
            zwp_text_input_v3::REQ_COMMIT_OPCODE => {
                if let Some(on) = self.pending_enable.take() {
                    self.enabled = on;
                    self.cursor = None;
                }
                if let Some(secret) = self.pending_secret.take() {
                    self.secret = secret;
                }
                if let Some(c) = self.pending_cursor.take() {
                    self.cursor = Some(c);
                }
            }
            _ => {}
        }
        turned
    }
}

/// Whether a content type is a password field's. `sensitive_data` alone is not: it only asks that
/// the text is not kept.
fn hides_text(hint: u32, purpose: u32) -> bool {
    use zwp_text_input_v3::{ContentHint, ContentPurpose};
    ContentHint::from_bits_truncate(hint).contains(ContentHint::HiddenText)
        || matches!(
            ContentPurpose::try_from(purpose),
            Ok(ContentPurpose::Password | ContentPurpose::Pin)
        )
}

/// A text input Smithay made, wrapped so Reprise sees its enable state, whether it takes a
/// password, and its cursor rectangle: Smithay keeps them to itself and hands the rectangle
/// on only to an input method's popup, which an input method makes only
/// when it has candidates to show. The pickers open at that caret, and a
/// zoom follows it.
struct TiPeek {
    inner: Arc<dyn ObjectData<State>>,
}

impl ObjectData<State> for TiPeek {
    fn request(
        self: Arc<Self>,
        handle: &Handle,
        data: &mut State,
        client_id: ClientId,
        msg: Message<ObjectId, std::os::fd::OwnedFd>,
    ) -> Option<Arc<dyn ObjectData<State>>> {
        let ints: Vec<i32> = msg
            .args
            .iter()
            .filter_map(|a| match a {
                Argument::Int(i) => Some(*i),
                Argument::Uint(u) => Some(*u as i32),
                _ => None,
            })
            .collect();
        let sender = msg.sender_id.clone();
        let turned = data
            .ime
            .cursors
            .entry(sender.clone())
            .or_default()
            .take(msg.opcode, &ints);
        if turned {
            // A sequence begun in one field ends with it. A window that lost the keyboard turns
            // its field off late.
            let mut focused = false;
            (data.seat.text_input()).with_focused_text_input(|ti, _| focused |= ti.id() == sender);
            if focused {
                data.end_client_compose();
            }
        }
        let commit = msg.opcode == zwp_text_input_v3::REQ_COMMIT_OPCODE;
        let inner = self.inner.clone();
        let ret = forward(self, inner, handle, data, client_id, msg);
        if commit {
            data.picker_caret_heard();
        }
        ret
    }

    fn destroyed(
        self: Arc<Self>,
        handle: &Handle,
        data: &mut State,
        client_id: ClientId,
        object_id: ObjectId,
    ) {
        data.ime.cursors.remove(&object_id);
        self.inner
            .clone()
            .destroyed(handle, data, client_id, object_id);
    }
}

/// A text input manager's data, wrapped to enter a text input made while its client has the
/// keyboard: Smithay enters one only for an input method.
struct TiMaker {
    inner: Arc<dyn ObjectData<State>>,
}

impl ObjectData<State> for TiMaker {
    fn request(
        self: Arc<Self>,
        handle: &Handle,
        data: &mut State,
        client_id: ClientId,
        msg: Message<ObjectId, std::os::fd::OwnedFd>,
    ) -> Option<Arc<dyn ObjectData<State>>> {
        let made = match (msg.opcode, msg.args.first()) {
            (zwp_text_input_manager_v3::REQ_GET_TEXT_INPUT_OPCODE, Some(Argument::NewId(id))) => {
                Some(id.clone())
            }
            _ => None,
        };
        let inner = self.inner.clone();
        let ret = forward(self, inner, handle, data, client_id, msg)?;
        if let Some(id) = made
            && !data.seat.input_method().has_instance()
        {
            (data.seat.text_input()).with_focused_text_input(|ti, surface| {
                if ti.id() == id {
                    ti.enter(surface);
                }
            });
        }
        Some(Arc::new(TiPeek { inner: ret }))
    }

    fn destroyed(
        self: Arc<Self>,
        handle: &Handle,
        data: &mut State,
        client_id: ClientId,
        object_id: ObjectId,
    ) {
        self.inner
            .clone()
            .destroyed(handle, data, client_id, object_id);
    }
}

/// Whether `surface`'s client made a text input, so entering it can bring a caret report.
pub fn has_text_input(state: &State, surface: &WlSurface) -> bool {
    let Some(client) = surface.client() else {
        return false;
    };
    let mut found = false;
    let _ = state
        .dh
        .backend_handle()
        .with_all_objects_for(client.id(), |o| {
            found |= o.interface().name == ZwpTextInputV3::interface().name;
        });
    found
}

fn vk_passes(state: &State, opcode: u16) -> bool {
    vk_request_passes(opcode, keys_shut(state))
}

fn vk_divert(state: &mut State, msg: &Message<ObjectId, std::os::fd::OwnedFd>) -> bool {
    match (msg.opcode, &msg.args[..]) {
        (zwp_virtual_keyboard_v1::REQ_KEY_OPCODE, [_, Argument::Uint(key), Argument::Uint(st)]) => {
            state.ime_field_key(*key, *st == 1)
        }
        _ => false,
    }
}

#[derive(Default)]
pub struct KeySplit {
    grabbed: Vec<u32>,
}

impl KeySplit {
    pub fn goes_to_grab(&mut self, keycode: u32, pressed: bool, grab: bool) -> bool {
        if pressed {
            if grab && !self.grabbed.contains(&keycode) {
                self.grabbed.push(keycode);
            }
            return grab;
        }
        let held = self.grabbed.contains(&keycode);
        self.grabbed.retain(|&k| k != keycode);
        held && grab
    }
}

/// How long a key parked for the input method waits for its grab.
const PARK_WAIT: Duration = Duration::from_millis(200);

/// The keys from the one that opened Reprise's field until the input method held the keyboard.
enum Parked {
    /// Waiting since `at`: each key's evdev code, time and whether it went down, in order.
    Waiting {
        at: Instant,
        keys: Vec<(u32, u32, bool)>,
    },
    /// Sent into the grab: the parked keys' releases follow them there.
    Sent,
    /// Typed into the field: their releases go nowhere.
    Typed,
}

/// The modifiers the input method's keyboard grab last heard, so each state reaches it once.
#[derive(Default)]
struct HeardMods(Option<SerializedMods>);

impl HeardMods {
    fn heard(&mut self, mods: SerializedMods) {
        self.0 = Some(mods);
    }

    /// `now`, unless the grab already holds it.
    fn unheard(&mut self, now: SerializedMods) -> Option<SerializedMods> {
        (self.0 != Some(now)).then(|| {
            self.0 = Some(now);
            now
        })
    }
}

/// Where a `size` popup for `caret` opens inside `area`: below the caret, or above it when
/// there is more room there. A caret outside `area` (the pointer on a bar) counts as its edge.
pub fn popup_origin(caret: Rect, size: (i32, i32), area: Rect) -> (i32, i32) {
    let (w, h) = size;
    let top = caret.y.max(area.y).min(area.bottom());
    let bottom = caret.bottom().max(area.y).min(area.bottom());
    let below = area.bottom() - bottom;
    let above = top - area.y;
    let y = if below < h && above > below {
        top - h
    } else {
        bottom
    };
    let x = caret.x.min(area.right() - w).max(area.x);
    (x, y)
}

struct SplitGrab {
    im: InputMethodKeyboardGrab,
    handle: InputMethodHandle,
    split: KeySplit,
    start: KeyboardGrabStartData<State>,
}

impl KeyboardGrab<State> for SplitGrab {
    fn input(
        &mut self,
        data: &mut State,
        handle: &mut KeyboardInnerHandle<'_, State>,
        keycode: Keycode,
        key_state: KeyState,
        modifiers: Option<ModifiersState>,
        serial: Serial,
        time: smithay::backend::input::InputTime,
    ) {
        let grab = self.handle.keyboard_grabbed() && !keys_shut(data);
        let pressed = key_state == KeyState::Pressed;
        let app = data.inputproto.source == InputSource::App;
        if app
            && !pressed
            && let Some(k) = data.ime.vk.app_keys.get_mut(&keycode)
        {
            k.held = false;
        }
        if !data.ime.vk_key && self.split.goes_to_grab(keycode.raw(), pressed, grab) {
            if pressed && app {
                let im = self.handle.keyboard_grab_client().map(|c| c.id());
                if data.ime.vk.app_im != im {
                    data.ime.vk.app_keys.clear();
                    data.ime.vk.app_im = im;
                }
                // An echo of the key's last press may still come: two sessions' key is neither's.
                let last = data.ime.vk.app_keys.get(&keycode);
                let session = (data.inputproto.session)
                    .filter(|s| last.is_none_or(|k| k.session == Some(*s)));
                let key = AppKey {
                    session,
                    held: true,
                };
                data.ime.vk.app_keys.insert(keycode, key);
            } else if pressed {
                data.ime.vk.app_keys.remove(&keycode);
            }
            if pressed {
                let session = data.inputproto.session;
                let vk = &mut data.ime.vk;
                vk.turn_session = session.filter(|_| !vk.app_turn || vk.turn_session == session);
                vk.app_turn = app;
                data.ime.vk.app_answered = false;
            }
            self.im
                .input(data, handle, keycode, key_state, modifiers, serial, time);
            if let Some(m) = modifiers {
                data.ime.heard.heard(m.serialized);
            }
        } else {
            handle.input(data, keycode, key_state, modifiers, serial, time);
        }
    }

    // A key the input method took never reached the client, so the handle drops its repeats.
    fn input_repeat(
        &mut self,
        data: &mut State,
        handle: &mut KeyboardInnerHandle<'_, State>,
        keycode: Keycode,
        serial: Serial,
        time: smithay::backend::input::InputTime,
    ) {
        handle.input_repeat(data, keycode, serial, time);
    }

    fn set_focus(
        &mut self,
        data: &mut State,
        handle: &mut KeyboardInnerHandle<'_, State>,
        focus: Option<<State as SeatHandler>::KeyboardFocus>,
        serial: Serial,
    ) {
        handle.set_focus(data, focus, serial);
    }

    fn start_data(&self) -> &KeyboardGrabStartData<State> {
        &self.start
    }

    fn unset(&mut self, data: &mut State) {
        KeyboardGrab::<State>::unset(&mut self.im, data);
    }
}

enum KeyboardHolder {
    Nothing,
    /// The input method's grab, as Smithay set it or wrapped in a `SplitGrab`.
    InputMethod,
    Other,
}

/// Whether open client popups take back the keyboard grab from `holder`. An input method's
/// live grab keeps the keyboard: it serves a text field inside the popups.
fn popup_grab_returns(popups_open: bool, holder: &KeyboardHolder) -> bool {
    popups_open && matches!(holder, KeyboardHolder::Nothing)
}

pub fn ime_holds_keyboard(kb: &smithay::input::keyboard::KeyboardHandle<State>) -> bool {
    kb.with_grab(|_, g| g.downcast_ref::<SplitGrab>().is_some())
        .unwrap_or(false)
}

impl State {
    /// The press of `code`, on its way to the focused client, through its compose sequence: true
    /// when the sequence took it, so the client hears the composed text and not the key. A client
    /// with no text input at work composes for itself, an input method that grabbed the keyboard
    /// composes for all, and a game keeps its text input at work while it plays by the keys.
    pub fn compose_client_key(&mut self, code: Keycode) -> bool {
        let ti = self.seat.text_input().clone();
        let mut active = false;
        ti.with_active_text_input(|_, _| active = true);
        if !active
            || self.seat.input_method().keyboard_grabbed()
            || self.keys_go_to_a_constrained_pointer()
        {
            self.end_client_compose();
            return false;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return false;
        };
        // Held down on another keyboard: the client has its press and waits for its release.
        if keyboard.pressed_keys().contains(&code) {
            return false;
        }
        let mods = keyboard.modifier_state();
        // `compose_chord` has seen to a chord.
        if mods.ctrl || mods.alt || mods.logo {
            return false;
        }
        let sym = keyboard.with_xkb_state(self, |ctx| {
            let xkb = ctx.xkb().lock().unwrap();
            // SAFETY: the state is only read here; no reference to it outlives the lock.
            unsafe { xkb.state() }.key_get_one_sym(code).raw()
        });
        let Some(table) = self.compose.as_ref() else {
            return false;
        };
        let compose = (self.ime.compose).get_or_insert_with(|| Compose::over(table));
        let press = compose.press(sym);
        if !press.text.is_empty() {
            ti.with_active_text_input(|ti, _| ti.commit_string(Some(press.text.to_string())));
            ti.done(false);
        }
        press.took
    }

    /// The press of `code`, whoever it goes to but the lock or the login screen: a shortcut drops
    /// the sequence begun in the focused client's field and in Reprise's own
    /// ([`reprisekit::compose::Sequence::chord`]).
    pub fn compose_chord(&mut self, code: Keycode) {
        if self.ime.compose.is_none() && self.ime.own_compose.is_none() {
            return;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let mods = keyboard.modifier_state();
        if !(mods.ctrl || mods.alt || mods.logo) || keyboard.pressed_keys().contains(&code) {
            return;
        }
        let sym = keyboard.with_xkb_state(self, |ctx| {
            let xkb = ctx.xkb().lock().unwrap();
            // SAFETY: the state is only read here; no reference to it outlives the lock.
            unsafe { xkb.state() }.key_get_one_sym(code).raw()
        });
        let mut field = None;
        (self.seat.text_input()).with_active_text_input(|ti, _| field = Some(ti.id()));
        // The keyring's prompt hides its text and does not say so.
        let prompter = (self.client_hearing_keys())
            .and_then(|s| self.surface_pid(&s))
            .is_some_and(crate::mapfocus::runs_prompter);
        let ime = &mut self.ime;
        if let Some(compose) = ime.compose.as_mut() {
            let ti = field.and_then(|id| ime.cursors.get(&id));
            compose.chord(sym, prompter || ti.is_some_and(|ti| ti.secret));
        }
        if let Some((field, compose)) = ime.own_compose.as_mut() {
            let drawn = ime.drawn.as_ref().filter(|d| d.editor == field.editor);
            compose.chord(sym, drawn.is_some_and(|d| d.spot.secret));
        }
    }

    /// The keyboard went to another field: a sequence begun in the last one ends.
    pub fn end_client_compose(&mut self) {
        self.ime.compose = None;
    }

    /// The keyboard entered another window, where a client says anew what its field takes.
    pub fn text_inputs_entered(&mut self) {
        self.end_client_compose();
        for ti in self.ime.cursors.values_mut() {
            ti.secret = false;
        }
    }

    pub fn ime_sync_grab(&mut self) {
        if self.desktop_locked() {
            self.ime_park_grab();
            return;
        }
        self.ime_return_popup_grab();
        let handle = self.seat.input_method().clone();
        if !handle.keyboard_grabbed() {
            // The window heard modifiers only through the input method while it held the keyboard.
            if self.ime.grab.take().is_some()
                && let Some(kb) = self.seat.get_keyboard()
            {
                kb.advertise_modifier_state(self);
            }
            self.ime.heard = HeardMods::default();
            // The app may still hold a key whose echo comes after the grab.
            let held = (self.seat.get_keyboard()).map_or_else(HashSet::new, |kb| kb.pressed_keys());
            (self.ime.vk.app_keys).retain(|k, a| a.held && held.contains(k));
            return;
        }
        let Some(kb) = self.seat.get_keyboard() else {
            return;
        };
        let fresh = kb
            .with_grab(|_, g| g.downcast_ref::<InputMethodKeyboardGrab>().cloned())
            .flatten();
        // Smithay tells a new grab the modifiers as it starts; a grab coming back from a menu's
        // hears what changed while the menu held the keyboard.
        let regained = fresh.is_none();
        let im = match fresh {
            Some(im) => {
                self.ime.heard.heard(kb.modifier_state().serialized);
                im
            }
            None if !kb.is_grabbed() => match self.ime.grab.clone() {
                Some(im) => im,
                None => return,
            },
            None => return,
        };
        self.ime.grab = Some(im.clone());
        let grab = SplitGrab {
            im,
            handle,
            split: KeySplit::default(),
            start: KeyboardGrabStartData { focus: None },
        };
        kb.set_grab(self, grab, SERIAL_COUNTER.next_serial());
        if regained {
            self.ime_grab_modifiers();
        }
    }

    /// Smithay installs an input method's grab whenever it asks, the lock
    /// notwithstanding: it comes off the keyboard and goes back on unlock.
    fn ime_park_grab(&mut self) {
        let Some(kb) = self.seat.get_keyboard() else {
            return;
        };
        let held = kb
            .with_grab(|_, g| {
                g.downcast_ref::<InputMethodKeyboardGrab>()
                    .cloned()
                    .or_else(|| g.downcast_ref::<SplitGrab>().map(|s| s.im.clone()))
            })
            .flatten();
        if let Some(im) = held {
            self.ime.grab = Some(im);
            kb.unset_grab(self);
        }
    }

    /// Smithay hands an input method's grab the keyboard over a client
    /// popup's grab, and the grab object's destruction unsets whatever grab
    /// holds the keyboard: an input method releasing its grab while a menu
    /// is open left the menu without its keyboard grab, and the keys after
    /// the menu closed went to the gone menu. Once nothing holds the
    /// keyboard and the pointer still holds the popups, their keyboard grab
    /// goes back.
    fn ime_return_popup_grab(&mut self) {
        let (Some(kb), Some(pointer)) = (self.seat.get_keyboard(), self.seat.get_pointer()) else {
            return;
        };
        let Some(popup) = crate::popupgrab::holding(&pointer) else {
            return;
        };
        let holder = kb
            .with_grab(|_, g| {
                if g.downcast_ref::<InputMethodKeyboardGrab>().is_some()
                    || g.downcast_ref::<SplitGrab>().is_some()
                {
                    KeyboardHolder::InputMethod
                } else {
                    KeyboardHolder::Other
                }
            })
            .unwrap_or(KeyboardHolder::Nothing);
        if !popup_grab_returns(!popup.has_ended(), &holder) {
            return;
        }
        kb.set_grab(self, PopupKeyboardGrab::new(&popup), popup.serial());
    }

    /// A key that changed the modifiers went past the input method's grab
    /// (one of Reprise's own keys, or a release whose press the grab did
    /// not see): the grab hears the new state. Smithay tells it the
    /// modifiers only with a key it gets, so the Super of the Super+R that
    /// opened the Run box stayed down for it, and it passed every key on
    /// untouched until the next modifier it saw. A state the grab already
    /// heard is not sent again.
    pub fn ime_grab_modifiers(&mut self) {
        if !self.seat.input_method().keyboard_grabbed() {
            return;
        }
        let Some(kb) = self.seat.get_keyboard() else {
            return;
        };
        if !self.ime.grab_object.as_ref().is_some_and(|g| g.is_alive()) {
            self.ime.grab_object = self.find_grab_object();
        }
        let Some(grab) = &self.ime.grab_object else {
            return;
        };
        let Some(m) = self.ime.heard.unheard(kb.modifier_state().serialized) else {
            return;
        };
        grab.modifiers(
            SERIAL_COUNTER.next_serial().into(),
            m.depressed,
            m.latched,
            m.locked,
            m.layout_effective,
        );
    }

    /// Holds evdev key `code`, pressed at `time`, for the input method when it serves the field
    /// but has no keyboard grab yet (fcitx5 grabs once it hears the field activate). The grab
    /// hears it when it comes (`ime_send_parked`); after [`PARK_WAIT`] the field takes it.
    pub fn ime_park_key(&mut self, code: u32, time: u32) -> bool {
        if !self.ime.field.active() || self.ime_takes_field_keys() {
            return false;
        }
        let at = Instant::now();
        let keys = vec![(code, time, true)];
        self.ime.parked = Some(Parked::Waiting { at, keys });
        let timer = Timer::from_duration(PARK_WAIT);
        let _ = self.handle.insert_source(timer, move |_, _, state| {
            state.ime_parked_late(at);
            TimeoutAction::Drop
        });
        true
    }

    /// Whether parked keys wait for the grab: a field key pressed now queues behind them.
    pub fn ime_parking(&self) -> bool {
        matches!(self.ime.parked, Some(Parked::Waiting { .. }))
    }

    /// Evdev key `code` went down or up at `time` behind the parked keys.
    pub fn ime_park_more(&mut self, code: u32, time: u32, pressed: bool) {
        if let Some(Parked::Waiting { keys, .. }) = &mut self.ime.parked {
            keys.push((code, time, pressed));
        } else if matches!(self.ime.parked, Some(Parked::Sent)) {
            self.ime_grab_key(code, time, pressed);
        }
    }

    /// Sends the parked keys into the input method's grab, once one serves the field.
    pub fn ime_send_parked(&mut self) {
        if !self.ime_parking() || !self.ime_takes_field_keys() {
            return;
        }
        if let Some(Parked::Waiting { keys, .. }) = self.ime.parked.replace(Parked::Sent) {
            for (code, time, pressed) in keys {
                self.ime_grab_key(code, time, pressed);
            }
        }
    }

    fn ime_grab_key(&mut self, code: u32, time: u32, pressed: bool) {
        if !self.ime.grab_object.as_ref().is_some_and(|g| g.is_alive()) {
            self.ime.grab_object = self.find_grab_object();
        }
        let state = match pressed {
            true => wl_keyboard::KeyState::Pressed,
            false => wl_keyboard::KeyState::Released,
        };
        if let Some(grab) = &self.ime.grab_object {
            grab.key(SERIAL_COUNTER.next_serial().into(), time, code, state);
        }
    }

    /// No grab came for the keys parked at `at`: the field types them.
    fn ime_parked_late(&mut self, at: Instant) {
        if !matches!(&self.ime.parked, Some(Parked::Waiting { at: a, .. }) if *a == at) {
            return;
        }
        let Some(Parked::Waiting { keys, .. }) = self.ime.parked.replace(Parked::Typed) else {
            return;
        };
        let Some(editor) = self.editor() else {
            return;
        };
        for (code, _, pressed) in keys {
            if pressed {
                self.field_key_code(editor, code);
            }
        }
        self.redraw_editor(editor);
    }

    fn find_grab_object(&self) -> Option<ZwpInputMethodKeyboardGrabV2> {
        let client = self.ime.im.as_ref()?.client()?;
        let handle = self.dh.backend_handle();
        let mut found = None;
        let _ = handle.with_all_objects_for(client.id(), |o| {
            if o.interface().name == ZwpInputMethodKeyboardGrabV2::interface().name {
                found = Some(o);
            }
        });
        ZwpInputMethodKeyboardGrabV2::from_id(&self.dh, found?).ok()
    }

    pub fn ime_commit(&mut self, surface: &WlSurface) {
        if self
            .ime
            .popup
            .as_ref()
            .is_some_and(|p| &p.surface == surface)
        {
            self.place_ime_popup();
        }
    }

    /// Place the candidate popup by the caret, asking for frames where it left and where it
    /// shows.
    pub fn place_ime_popup(&mut self) {
        self.redraw_changed(|s| s.place_ime_popup_now());
    }

    fn place_ime_popup_now(&mut self) {
        let Some(p) = self.ime.popup.as_ref() else {
            return;
        };
        let node = p.node;
        let surface = p.surface.clone();
        let mapped = p.role.is_alive()
            && with_renderer_surface_state(&surface, |s| s.buffer().is_some()).unwrap_or(false);
        let caret = match self.ime.field.caret() {
            Some(c) => mapped.then_some(c),
            None => p
                .popup
                .as_ref()
                .and_then(|pp| pp.get_parent().map(|parent| (pp, parent)))
                .filter(|_| mapped)
                .and_then(|(pp, parent)| {
                    self.surface_rect(&parent.surface, pp.text_input_rectangle())
                }),
        };
        let Some(caret) = caret else {
            self.scene.set_enabled(node, false);
            return;
        };
        let size = bbox_from_surface_tree(&surface, (0, 0)).size;
        let out = self.layout_box(
            self.output_at(
                f64::from(caret.x + caret.width / 2),
                f64::from(caret.y + caret.height / 2),
            )
            .as_ref(),
        );
        let (x, y) = if out.width > 0 {
            popup_origin(caret, (size.w, size.h), out)
        } else {
            (caret.x, caret.bottom())
        };
        // A balloon's reply field sits on the overlay layer: its popup goes
        // there too, over the balloon's tail.
        let reply =
            self.editor() == Some(crate::caret::Editor::NotifyReply) && self.ime.field.active();
        let layer = if reply {
            self.layers.overlay
        } else {
            self.layers.menu
        };
        self.scene.reparent(node, layer);
        self.scene.set_position(node, x, y);
        self.scene.raise_to_top(node);
        self.scene.set_enabled(node, true);
        let local = Rect::new(caret.x - x, caret.y - y, caret.width, caret.height);
        if let Some(p) = self.ime.popup.as_mut()
            && p.sent != Some(local)
        {
            p.sent = Some(local);
            p.role
                .text_input_rectangle(local.x, local.y, local.width, local.height);
        }
    }

    /// `rect`, local to `surface`, in layout coordinates while `surface` is shown. A text
    /// input that reports no caret leaves it empty at the surface's origin, so the popup still
    /// opens by the window.
    pub(crate) fn surface_rect(
        &self,
        surface: &WlSurface,
        rect: Rectangle<i32, Logical>,
    ) -> Option<Rect> {
        let node = self.scene.surface_node(surface)?;
        let (origin, shown) = self.scene.coords(node)?;
        shown.then(|| {
            Rect::new(
                origin.x + rect.loc.x,
                origin.y + rect.loc.y,
                rect.size.w,
                rect.size.h,
            )
        })
    }

    pub fn text_caret(&self) -> Option<Rect> {
        if let Some(pp) = self.ime.popup.as_ref().and_then(|p| p.popup.as_ref())
            && let Some(parent) = pp.get_parent()
        {
            let rect = pp.text_input_rectangle();
            if !(rect.is_empty() && rect.loc == (0, 0).into()) {
                return self.surface_rect(&parent.surface, rect);
            }
        }
        let mut found = None;
        self.seat
            .text_input()
            .with_active_text_input(|ti, surface| {
                if let Some(TiState {
                    enabled: true,
                    cursor: Some(c),
                    ..
                }) = self.ime.cursors.get(&ti.id())
                {
                    found = Some((surface.clone(), *c));
                }
            });
        let (surface, c) = found?;
        self.surface_rect(
            &surface,
            Rectangle::new((c.x, c.y).into(), (c.width, c.height).into()),
        )
    }

    pub fn ime_adopt_popup(&mut self, role: ZwpInputPopupSurfaceV2, surface: WlSurface) {
        self.redraw_changed(|s| s.ime_adopt_popup_now(role, surface));
    }

    fn ime_adopt_popup_now(&mut self, role: ZwpInputPopupSurfaceV2, surface: WlSurface) {
        match self.ime.popup.as_mut() {
            Some(p) if p.surface == surface => {
                p.role = role;
                p.sent = None;
            }
            _ => {
                if let Some(old) = self.ime.popup.take() {
                    self.scene.destroy(old.node);
                }
                let node = self.scene.surface_create(self.layers.menu, surface.clone());
                self.scene.set_enabled(node, false);
                add_destruction_hook::<State, _>(&surface, |state, s| state.ime_popup_gone(s));
                self.ime.popup = Some(ImePopup {
                    surface,
                    role,
                    popup: None,
                    node,
                    sent: None,
                });
            }
        }
        self.place_ime_popup();
    }

    fn ime_popup_gone(&mut self, surface: &WlSurface) {
        if let Some(p) = self.ime.popup.take_if(|p| &p.surface == surface) {
            self.redraw_changed(|s| s.scene.destroy(p.node));
        }
    }
}

impl InputMethodHandler for State {
    fn new_popup(&mut self, popup: PopupSurface) {
        let (role, surface) = (popup.surface_role.clone(), popup.wl_surface().clone());
        self.ime_adopt_popup(role, surface);
        if let Some(p) = self.ime.popup.as_mut() {
            p.popup = Some(popup);
        }
        self.place_ime_popup();
    }

    fn dismiss_popup(&mut self, popup: PopupSurface) {
        if let Some(pp) = self.ime.popup.as_mut().and_then(|p| p.popup.as_mut())
            && *pp == popup
        {
            pp.set_parent(None);
        }
        self.place_ime_popup();
    }

    fn popup_repositioned(&mut self, _popup: PopupSurface) {
        if let Some(p) = self.ime.popup.as_mut() {
            p.sent = None;
        }
        self.place_ime_popup();
    }

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        self.scene
            .surface_node(parent)
            .and_then(|n| self.scene.extents(n))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod guard_tests {
    use super::VkGuard;
    use smithay::reexports::wayland_server::{
        self as ws, Display, Resource,
        protocol::{wl_compositor::WlCompositor, wl_region::WlRegion},
    };
    use std::sync::Arc;
    use wayland_client::{
        self as wc, Connection, EventQueue, Proxy,
        protocol::{
            wl_compositor::WlCompositor as CCompositor, wl_region::WlRegion as CRegion, wl_registry,
        },
    };

    #[derive(Default)]
    struct Server {
        region: Option<WlRegion>,
        adds: u32,
    }
    impl ws::GlobalDispatch<WlCompositor, ()> for Server {
        fn bind(
            _: &mut Self,
            _: &ws::DisplayHandle,
            _: &ws::Client,
            new: ws::New<WlCompositor>,
            _: &(),
            init: &mut ws::DataInit<'_, Self>,
        ) {
            init.init(new, ());
        }
    }
    impl ws::Dispatch<WlCompositor, ()> for Server {
        fn request(
            st: &mut Self,
            _: &ws::Client,
            _: &WlCompositor,
            req: ws::protocol::wl_compositor::Request,
            _: &(),
            _: &ws::DisplayHandle,
            init: &mut ws::DataInit<'_, Self>,
        ) {
            if let ws::protocol::wl_compositor::Request::CreateRegion { id } = req {
                st.region = Some(init.init(id, ()));
            }
        }
    }
    impl ws::Dispatch<WlRegion, ()> for Server {
        fn request(
            st: &mut Self,
            _: &ws::Client,
            _: &WlRegion,
            req: ws::protocol::wl_region::Request,
            _: &(),
            _: &ws::DisplayHandle,
            _: &mut ws::DataInit<'_, Self>,
        ) {
            if let ws::protocol::wl_region::Request::Add { .. } = req {
                st.adds += 1;
            }
        }
    }

    #[derive(Default)]
    struct ClientSide {
        compositor: Option<u32>,
    }
    impl wc::Dispatch<wl_registry::WlRegistry, ()> for ClientSide {
        fn event(
            st: &mut Self,
            _: &wl_registry::WlRegistry,
            ev: wl_registry::Event,
            _: &(),
            _: &Connection,
            _: &wc::QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name, interface, ..
            } = ev
                && interface == "wl_compositor"
            {
                st.compositor = Some(name);
            }
        }
    }
    wc::delegate_noop!(ClientSide: ignore CCompositor);
    wc::delegate_noop!(ClientSide: ignore CRegion);

    fn turn(
        display: &mut Display<Server>,
        srv: &mut Server,
        q: &mut EventQueue<ClientSide>,
        cs: &mut ClientSide,
    ) {
        q.flush().expect("client flush");
        display.dispatch_clients(srv).expect("dispatch");
        display.flush_clients().expect("server flush");
        q.dispatch_pending(cs).expect("client dispatch");
        if let Some(guard) = q.prepare_read() {
            let _ = guard.read();
        }
        q.dispatch_pending(cs).expect("client dispatch");
    }

    #[test]
    fn a_guarded_object_still_takes_the_requests_that_pass() {
        let mut display: Display<Server> = Display::new().expect("display");
        let dh = display.handle();
        dh.create_global::<Server, WlCompositor, ()>(4, ());
        let (a, b) = std::os::unix::net::UnixStream::pair().expect("pair");
        dh.clone()
            .insert_client(a, Arc::new(NoData))
            .expect("client");
        let conn = Connection::from_socket(b).expect("connection");
        let mut q = conn.new_event_queue::<ClientSide>();
        let qh = q.handle();
        let mut srv = Server::default();
        let mut cs = ClientSide::default();
        let registry = conn.display().get_registry(&qh, ());
        turn(&mut display, &mut srv, &mut q, &mut cs);
        let name = cs.compositor.expect("the compositor global");
        let compositor: CCompositor = registry.bind(name, 4, &qh, ());
        let region = compositor.create_region(&qh, ());
        turn(&mut display, &mut srv, &mut q, &mut cs);
        let id = srv.region.as_ref().expect("the region").id();
        let handle = dh.backend_handle();
        let inner = handle.get_object_data::<Server>(id.clone()).expect("data");
        let guard = VkGuard::<Server> {
            inner,
            passes: |_, _| true,
            divert: |_, _| false,
        };
        handle
            .set_object_data::<Server>(id.clone(), Arc::new(guard))
            .expect("set");
        region.add(0, 0, 1, 1);
        turn(&mut display, &mut srv, &mut q, &mut cs);
        region.add(0, 0, 2, 2);
        turn(&mut display, &mut srv, &mut q, &mut cs);
        assert_eq!(srv.adds, 2, "both requests went through the guard");
        let back = handle.get_object_data::<Server>(id).expect("data");
        assert!(
            back.is::<VkGuard<Server>>(),
            "the guard is back on the object"
        );
        assert!(region.is_alive());
    }

    struct NoData;
    impl ws::backend::ClientData for NoData {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_popups_take_their_keyboard_grab_back_once_the_input_method_releases_it() {
        use KeyboardHolder::*;
        assert!(
            popup_grab_returns(true, &Nothing),
            "unset by the grab object's end"
        );
        assert!(
            !popup_grab_returns(true, &InputMethod),
            "the input method serves a field inside the popups"
        );
        assert!(
            !popup_grab_returns(true, &Other),
            "the popups' own grab stays"
        );
        assert!(
            !popup_grab_returns(false, &Nothing),
            "closed popups take nothing"
        );
        assert!(!popup_grab_returns(false, &InputMethod));
    }

    #[test]
    fn a_text_input_caret_counts_once_committed_and_enabled() {
        use zwp_text_input_v3::{
            REQ_COMMIT_OPCODE as COMMIT, REQ_DISABLE_OPCODE as DISABLE,
            REQ_ENABLE_OPCODE as ENABLE, REQ_SET_CURSOR_RECTANGLE_OPCODE as CURSOR,
        };
        let mut ti = TiState::default();
        ti.take(ENABLE, &[]);
        ti.take(CURSOR, &[10, 20, 2, 16]);
        assert_eq!(
            (ti.enabled, ti.cursor),
            (false, None),
            "nothing before the commit"
        );
        ti.take(COMMIT, &[]);
        assert_eq!(
            (ti.enabled, ti.cursor),
            (true, Some(Rect::new(10, 20, 2, 16)))
        );
        ti.take(CURSOR, &[30, 20, 2, 16]);
        ti.take(COMMIT, &[]);
        assert_eq!(
            ti.cursor,
            Some(Rect::new(30, 20, 2, 16)),
            "a later commit moves it"
        );
        ti.take(COMMIT, &[]);
        assert_eq!(
            ti.cursor,
            Some(Rect::new(30, 20, 2, 16)),
            "a bare commit keeps it"
        );
        ti.take(DISABLE, &[]);
        ti.take(COMMIT, &[]);
        assert_eq!((ti.enabled, ti.cursor), (false, None), "disabled: no caret");
        ti.take(ENABLE, &[]);
        ti.take(COMMIT, &[]);
        assert_eq!(
            (ti.enabled, ti.cursor),
            (true, None),
            "enabled again from clean"
        );
    }

    #[test]
    fn a_text_input_is_a_password_field_from_the_commit_that_says_so() {
        use zwp_text_input_v3::{
            ContentPurpose, REQ_COMMIT_OPCODE as COMMIT, REQ_ENABLE_OPCODE as ENABLE,
            REQ_SET_CONTENT_TYPE_OPCODE as CONTENT,
        };
        let password = [0, u32::from(ContentPurpose::Password) as i32];
        let mut ti = TiState::default();
        ti.take(ENABLE, &[]);
        ti.take(CONTENT, &password);
        assert!(!ti.secret, "nothing before the commit");
        ti.take(COMMIT, &[]);
        ti.take(COMMIT, &[]);
        assert!(ti.secret, "a bare commit keeps it");
        ti.take(CONTENT, &[0, 0]);
        ti.take(COMMIT, &[]);
        assert!(!ti.secret, "a later commit makes it a plain field");
    }

    /// Qt sends the kind of a field once for all its fields of that kind.
    #[test]
    fn a_text_input_turned_off_and_on_again_stays_a_password_field() {
        use zwp_text_input_v3::{
            ContentPurpose, REQ_COMMIT_OPCODE as COMMIT, REQ_DISABLE_OPCODE as DISABLE,
            REQ_ENABLE_OPCODE as ENABLE, REQ_SET_CONTENT_TYPE_OPCODE as CONTENT,
        };
        let mut ti = TiState::default();
        ti.take(CONTENT, &[0, u32::from(ContentPurpose::Password) as i32]);
        for op in [COMMIT, DISABLE, COMMIT, ENABLE, COMMIT] {
            ti.take(op, &[]);
        }
        assert!(ti.enabled && ti.secret);
    }

    #[test]
    fn the_grab_hears_each_modifier_state_once() {
        let shift = SerializedMods {
            depressed: 1,
            ..Default::default()
        };
        let none = SerializedMods::default();
        let mut heard = HeardMods::default();
        assert_eq!(
            heard.unheard(none),
            Some(none),
            "a grab that heard nothing hears the state"
        );
        heard.heard(shift);
        assert_eq!(
            heard.unheard(shift),
            None,
            "Shift came with its key: no duplicate"
        );
        assert_eq!(
            heard.unheard(none),
            Some(none),
            "Shift released past the grab"
        );
        assert_eq!(heard.unheard(none), None, "the release is sent once");
    }

    const OUT: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };

    #[test]
    fn a_virtual_keyboard_types_nothing_while_the_keys_are_shut() {
        use zwp_virtual_keyboard_v1::{
            REQ_DESTROY_OPCODE, REQ_KEY_OPCODE, REQ_KEYMAP_OPCODE, REQ_MODIFIERS_OPCODE,
        };
        for op in [REQ_KEY_OPCODE, REQ_MODIFIERS_OPCODE] {
            assert!(!vk_request_passes(op, true), "opcode {op} is dropped");
            assert!(vk_request_passes(op, false), "opcode {op} passes unlocked");
        }
        for op in [REQ_KEYMAP_OPCODE, REQ_DESTROY_OPCODE] {
            assert!(vk_request_passes(op, true), "opcode {op} always passes");
        }
    }

    fn keymap_msg(fd: std::os::fd::OwnedFd, size: u32) -> Message<ObjectId, std::os::fd::OwnedFd> {
        Message {
            sender_id: ObjectId::null(),
            opcode: zwp_virtual_keyboard_v1::REQ_KEYMAP_OPCODE,
            args: [Argument::Uint(1), Argument::Fd(fd), Argument::Uint(size)]
                .into_iter()
                .collect(),
        }
    }

    #[test]
    fn a_keymap_goes_on_as_a_copy_of_what_its_file_holds() {
        use std::os::unix::fs::FileExt;
        let text = b"xkb_keymap {};\0";
        let fd = crate::eis::sealed_memfd(text).expect("memfd");
        let msg = copy_keymap(keymap_msg(fd, 1 << 20)).expect("a readable keymap");
        let [_, Argument::Fd(copy), Argument::Uint(size)] = &msg.args[..] else {
            panic!("the keymap's arguments");
        };
        assert_eq!(*size as usize, text.len(), "the size is the file's");
        let mut back = vec![0; text.len()];
        std::fs::File::from(copy.try_clone().unwrap())
            .read_exact_at(&mut back, 0)
            .unwrap();
        assert_eq!(back, text);
    }

    #[test]
    fn a_keymap_from_a_pipe_or_past_the_cap_is_refused() {
        let (read, _write) = std::io::pipe().unwrap();
        assert!(copy_keymap(keymap_msg(read.into(), 16)).is_none(), "a pipe");
        let fd = crate::eis::sealed_memfd(b"x").unwrap();
        assert!(
            copy_keymap(keymap_msg(fd, MAX_VK_KEYMAP + 1)).is_none(),
            "past the cap"
        );
    }

    #[test]
    fn popup_opens_under_the_caret_left_edges_aligned() {
        let caret = Rect::new(300, 200, 2, 18);
        assert_eq!(popup_origin(caret, (240, 30), OUT), (300, 218));
    }

    #[test]
    fn popup_flips_above_the_caret_at_the_bottom_edge() {
        let caret = Rect::new(300, 1050, 2, 18);
        assert_eq!(popup_origin(caret, (240, 30), OUT), (300, 1020));
    }

    #[test]
    fn popup_stays_below_when_there_is_less_room_above() {
        let caret = Rect::new(300, 10, 2, 1000);
        assert_eq!(popup_origin(caret, (240, 100), OUT), (300, 1010));
    }

    #[test]
    fn popup_moves_left_to_stay_on_the_output() {
        let caret = Rect::new(1800, 200, 2, 18);
        assert_eq!(popup_origin(caret, (240, 30), OUT), (1680, 218));
    }

    #[test]
    fn popup_uses_the_second_output_s_edges() {
        let right = Rect::new(1920, 0, 1280, 800);
        let caret = Rect::new(3100, 790, 2, 10);
        assert_eq!(popup_origin(caret, (200, 40), right), (3000, 750));
    }

    #[test]
    fn popup_anchored_on_a_bottom_bar_ends_at_the_bar_s_top() {
        let above_bar = Rect::new(0, 0, 1920, 1050);
        let pointer = Rect::new(1000, 1065, 1, 1);
        assert_eq!(popup_origin(pointer, (300, 400), above_bar), (1000, 650));
    }

    #[test]
    fn popup_anchored_on_a_top_bar_starts_under_the_bar() {
        let below_bar = Rect::new(0, 30, 1920, 1050);
        let pointer = Rect::new(1000, 10, 1, 1);
        assert_eq!(popup_origin(pointer, (300, 400), below_bar), (1000, 30));
    }

    #[test]
    fn a_release_goes_where_its_press_went() {
        let mut s = KeySplit::default();
        assert!(s.goes_to_grab(30, true, true));
        assert!(!s.goes_to_grab(30, false, false));
        assert!(!s.goes_to_grab(31, true, false));
        assert!(!s.goes_to_grab(31, false, true));
        assert!(s.goes_to_grab(32, true, true));
        assert!(s.goes_to_grab(32, false, true));
    }
}

#[cfg(test)]
mod harness_tests {
    use super::ime_holds_keyboard;
    use crate::{
        compositor::State,
        harness::{Harness, Popup, TestClient, Toplevel},
    };
    use smithay::desktop::PopupKeyboardGrab;

    const KEY_A: u32 = 30;
    const KEY_B: u32 = 48;
    const KEY_LEFTSHIFT: u32 = 42;

    fn focused_client() -> (Harness, TestClient, Toplevel) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        (h, c, t)
    }

    /// An input method client; with `grab`, its keyboard grab holds the keyboard.
    fn input_method(h: &mut Harness, grab: bool) -> TestClient {
        let mut m = h.connect();
        m.input_method();
        h.roundtrip(&mut m);
        if grab {
            m.grab_keyboard(0);
            h.roundtrip(&mut m);
            assert!(ime_holds_keyboard(&h.state.seat.get_keyboard().unwrap()));
        }
        m
    }

    /// Toplevel `t`'s client opens a grabbing popup from a click, as a menu does.
    fn open_menu(h: &mut Harness, c: &mut TestClient, t: Toplevel) -> Popup {
        let p = h.map_popup(c, t, 100, 80);
        let pointer = h.state.seat.get_pointer().unwrap();
        assert!(
            crate::popupgrab::holding(&pointer).is_some(),
            "the menu grabs"
        );
        p
    }

    fn popup_holds_keyboard(h: &Harness) -> bool {
        let kb = h.state.seat.get_keyboard().unwrap();
        kb.with_grab(|_, g| g.downcast_ref::<PopupKeyboardGrab<State>>().is_some())
            .unwrap_or(false)
    }

    fn tap(h: &mut Harness, code: u32) {
        h.key(code, true);
        h.key(code, false);
    }

    #[test]
    fn a_menus_keyboard_grab_survives_the_input_method_releasing_its_own() {
        let (mut h, mut c, t) = focused_client();
        let mut m = input_method(&mut h, true);
        let p = open_menu(&mut h, &mut c, t);
        assert!(popup_holds_keyboard(&h), "the menu takes the keyboard");
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&p.surface));
        m.release_grab(0);
        h.roundtrip(&mut m);
        assert!(popup_holds_keyboard(&h), "the menu has its grab back");
        c.hide_popup(&p);
        h.roundtrip(&mut c);
        c.side.keys.clear();
        tap(&mut h, KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.keys,
            [(KEY_A, true), (KEY_A, false)],
            "keys after the menu closed reach the window"
        );
    }

    #[test]
    fn an_input_method_grab_keeps_the_keyboard_inside_a_grabbing_popup_until_released() {
        let (mut h, mut c, t) = focused_client();
        let mut m = input_method(&mut h, false);
        open_menu(&mut h, &mut c, t);
        m.grab_keyboard(0);
        h.roundtrip(&mut m);
        c.side.keys.clear();
        tap(&mut h, KEY_A);
        h.roundtrip(&mut m);
        h.roundtrip(&mut c);
        assert_eq!(
            m.side.ims[0].grab_keys,
            [(KEY_A, true), (KEY_A, false)],
            "the input method serves a field inside the popup"
        );
        assert!(c.side.keys.is_empty(), "no raw key: {:?}", c.side.keys);
        m.release_grab(0);
        h.roundtrip(&mut m);
        assert!(popup_holds_keyboard(&h), "the popup has its grab back");
    }

    #[test]
    fn a_popup_without_a_grab_leaves_the_field_under_it_the_input_method() {
        let (mut h, mut c, t) = focused_client();
        let mut m = input_method(&mut h, false);
        let ti = c.text_input();
        h.roundtrip(&mut c);
        c.side.text_inputs[ti].enable();
        c.side.text_inputs[ti].commit();
        h.roundtrip(&mut c);
        m.grab_keyboard(0);
        h.roundtrip(&mut m);
        assert!(m.side.ims[0].active());
        let toplevel = c.side.keyboard_focus.clone();
        m.side.ims[0].events.clear();
        h.map_popup_ungrabbed(&mut c, t, (100, 80));
        let w = h.state.win(t.id).unwrap();
        let (x, y) = (w.x + w.geom.client.x, w.y + w.geom.client.y);
        h.click(f64::from(x + 20), f64::from(y + 20));
        h.roundtrip(&mut c);
        tap(&mut h, KEY_A);
        h.roundtrip(&mut m);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.keyboard_focus, toplevel,
            "a click on it moves no keys"
        );
        assert!(c.side.text_input_entered[ti]);
        assert_eq!(m.side.ims[0].events, [], "nothing ends the composing");
        assert_eq!(m.side.ims[0].grab_keys, [(KEY_A, true), (KEY_A, false)]);
    }

    #[test]
    fn the_input_methods_grab_hears_each_modifier_state_once() {
        let (mut h, _c, _) = focused_client();
        let mut m = input_method(&mut h, true);
        m.side.ims[0].grab_mods.clear();
        tap(&mut h, KEY_LEFTSHIFT);
        h.roundtrip(&mut m);
        assert_eq!(m.side.ims[0].grab_mods, [1, 0], "Shift down, then up");
    }

    #[test]
    fn the_input_methods_grab_hears_a_modifier_released_that_it_never_saw_go_down() {
        let (mut h, _c, _) = focused_client();
        let mut m = input_method(&mut h, false);
        h.key(KEY_LEFTSHIFT, true);
        m.grab_keyboard(0);
        h.roundtrip(&mut m);
        m.side.ims[0].grab_mods.clear();
        h.key(KEY_LEFTSHIFT, false);
        h.roundtrip(&mut m);
        assert_eq!(m.side.ims[0].grab_mods, [0], "Shift up");
    }

    #[test]
    fn the_candidate_popup_opens_under_a_zero_width_caret() {
        let (mut h, mut c, t) = focused_client();
        let mut m = input_method(&mut h, false);
        let ti = c.text_input();
        h.roundtrip(&mut c);
        let text_input = &c.side.text_inputs[ti];
        text_input.enable();
        text_input.set_cursor_rectangle(40, 30, 0, 18);
        text_input.commit();
        h.roundtrip(&mut c);
        h.roundtrip(&mut m);
        m.input_popup(0, 120, 60);
        h.roundtrip(&mut m);
        let window = (h.state.windows.iter())
            .find(|w| w.id == t.id)
            .expect("the window")
            .wl_surface()
            .clone();
        let scene = &h.state.scene;
        let (origin, _) = scene
            .coords(scene.surface_node(&window).expect("the window's node"))
            .expect("the window is placed");
        let popup = h.state.ime.popup.as_ref().expect("the candidate popup");
        let (at, shown) = scene.coords(popup.node).expect("the popup is placed");
        assert!(shown, "the popup is shown");
        assert_eq!(
            (at.x, at.y),
            (origin.x + 40, origin.y + 48),
            "the popup's top-left is the caret's bottom-left"
        );
    }

    #[test]
    fn the_candidate_popup_asks_for_frames_only_on_its_output() {
        use crate::backend::take_asked_outputs;
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let mut m = input_method(&mut h, false);
        let ti = c.text_input();
        h.roundtrip(&mut c);
        let text_input = &c.side.text_inputs[ti];
        text_input.enable();
        text_input.set_cursor_rectangle(40, 30, 0, 18);
        text_input.commit();
        h.roundtrip(&mut c);
        h.roundtrip(&mut m);
        h.settle_animations();
        take_asked_outputs();
        let popup = m.input_popup(0, 120, 60);
        h.roundtrip(&mut m);
        let node = h
            .state
            .ime
            .popup
            .as_ref()
            .expect("the candidate popup")
            .node;
        assert!(h.state.scene.enabled(node), "the popup shows");
        assert_eq!(take_asked_outputs(), ["TEST-1"], "it opens on TEST-1");
        let w = h.state.win(t.id).unwrap();
        let (x, y) = (w.x, w.y);
        h.state.move_to(t.id, x + 60, y + 40);
        assert_eq!(
            take_asked_outputs(),
            ["TEST-1"],
            "it follows the window on TEST-1"
        );
        popup.destroy();
        h.roundtrip(&mut m);
        assert!(h.state.ime.popup.is_none(), "the popup is gone");
        assert_eq!(take_asked_outputs(), ["TEST-1"], "it goes from TEST-1");
    }

    #[test]
    fn keys_under_a_locker_reach_its_surface_and_never_the_input_methods_grab() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut l = h.connect();
        let (_lock, surface) = h.map_lock_surface(&mut l);
        let mut m = input_method(&mut h, false);
        m.grab_keyboard(0);
        h.roundtrip(&mut m);
        assert!(!ime_holds_keyboard(&h.state.seat.get_keyboard().unwrap()));
        l.side.keys.clear();
        tap(&mut h, KEY_A);
        h.roundtrip(&mut m);
        h.roundtrip(&mut l);
        assert_eq!(l.side.keyboard_focus.as_ref(), Some(&surface));
        assert_eq!(
            l.side.keys,
            [(KEY_A, true), (KEY_A, false)],
            "the locker hears the key"
        );
        assert!(
            m.side.ims[0].grab_keys.is_empty(),
            "the grab heard {:?}",
            m.side.ims[0].grab_keys
        );
    }

    #[test]
    fn the_input_methods_grab_waits_out_the_lock() {
        for grab_while_locked in [false, true] {
            let (mut h, _c, _) = focused_client();
            let mut m = input_method(&mut h, !grab_while_locked);
            let mut l = h.connect();
            h.map_lock_surface(&mut l);
            if grab_while_locked {
                m.grab_keyboard(0);
            }
            h.roundtrip(&mut m);
            m.side.ims[0].grab_keys.clear();
            tap(&mut h, KEY_A);
            h.roundtrip(&mut m);
            h.roundtrip(&mut l);
            assert!(
                m.side.ims[0].grab_keys.is_empty(),
                "the grab heard {:?}",
                m.side.ims[0].grab_keys
            );
            assert_eq!(
                l.side.keys,
                [(KEY_A, true), (KEY_A, false)],
                "the locker hears the key"
            );
            crate::lockview::unlock(&mut h.state);
            tap(&mut h, KEY_B);
            h.roundtrip(&mut m);
            assert_eq!(
                m.side.ims[0].grab_keys,
                [(KEY_B, true), (KEY_B, false)],
                "after the unlock the grab hears the key"
            );
        }
    }

    #[test]
    fn a_virtual_keyboards_key_skips_the_input_methods_grab() {
        let (mut h, mut c, _) = focused_client();
        let mut m = input_method(&mut h, true);
        let vk = m.virtual_keyboard();
        h.roundtrip(&mut m);
        tap(&mut h, KEY_A);
        m.vk_key(vk, KEY_B, true);
        m.vk_key(vk, KEY_B, false);
        h.roundtrip(&mut m);
        h.roundtrip(&mut c);
        assert_eq!(
            m.side.ims[0].grab_keys,
            [(KEY_A, true), (KEY_A, false)],
            "the seat's key goes to the grab"
        );
        assert_eq!(
            c.side.keys,
            [(KEY_B, true), (KEY_B, false)],
            "the virtual keyboard's key goes to the window"
        );
    }

    #[test]
    fn the_input_methods_echo_of_a_held_key_goes_to_the_window_alone() {
        let (mut h, mut c, _) = focused_client();
        let mut m = input_method(&mut h, true);
        let vk = m.virtual_keyboard();
        h.roundtrip(&mut m);
        h.key(KEY_A, true);
        m.vk_key(vk, KEY_A, true);
        h.roundtrip(&mut m);
        h.key(KEY_A, false);
        m.vk_key(vk, KEY_A, false);
        h.roundtrip(&mut m);
        h.roundtrip(&mut c);
        assert_eq!(
            m.side.ims[0].grab_keys,
            [(KEY_A, true), (KEY_A, false)],
            "the grab hears the seat's press and its release"
        );
        assert_eq!(
            c.side.keys,
            [(KEY_A, true), (KEY_A, false)],
            "the window gets the echo once each way"
        );
        assert!(h.state.ime.vk.echoed.is_empty(), "the echo is settled");
    }

    const SHIFT_MASK: u32 = 1;

    fn last_mods(c: &TestClient) -> Option<u32> {
        c.side.key_log.iter().rev().find_map(|k| match k {
            crate::harness::KeyHeard::Mods(m) => Some(*m),
            _ => None,
        })
    }

    /// The seat's Shift goes down and the input method echoes it with its mask, as fcitx5 does.
    fn shift_down_echoed(h: &mut Harness, m: &mut TestClient, vk: usize) {
        h.key(KEY_LEFTSHIFT, true);
        m.vk_key(vk, KEY_LEFTSHIFT, true);
        m.vk_modifiers(vk, SHIFT_MASK, 0, 0);
        h.roundtrip(m);
    }

    #[test]
    fn an_input_method_that_swallows_the_shift_release_leaves_the_window_without_shift() {
        let (mut h, mut c, _) = focused_client();
        let mut m = input_method(&mut h, true);
        let vk = m.virtual_keyboard();
        h.roundtrip(&mut m);
        for round in 1..=2 {
            shift_down_echoed(&mut h, &mut m, vk);
            h.roundtrip(&mut c);
            assert_eq!(last_mods(&c), Some(SHIFT_MASK), "round {round}: Shift down");
            tap(&mut h, KEY_A);
            h.key(KEY_LEFTSHIFT, false);
            m.vk_modifiers(vk, 0, 0, 0);
            h.roundtrip(&mut m);
            h.roundtrip(&mut c);
            assert_eq!(last_mods(&c), Some(0), "round {round}: Shift up");
        }
        let releases = (m.side.ims[0].grab_keys.iter())
            .filter(|&&k| k == (KEY_LEFTSHIFT, false))
            .count();
        assert_eq!(releases, 2, "the grab hears both Shift releases");
        let kb = h.state.seat.get_keyboard().unwrap();
        assert!(!kb.modifier_state().shift, "the seat has no Shift");

        m.side.vks[vk].destroy();
        m.release_grab(0);
        m.destroy_input_method(0);
        h.roundtrip(&mut m);
        tap(&mut h, KEY_B);
        h.roundtrip(&mut c);
        assert_eq!(
            last_mods(&c),
            Some(0),
            "no Shift after the input method goes"
        );
    }

    #[test]
    fn an_input_method_gone_before_echoing_the_shift_release_leaves_the_window_without_shift() {
        let (mut h, mut c, _) = focused_client();
        let mut m = input_method(&mut h, true);
        let vk = m.virtual_keyboard();
        h.roundtrip(&mut m);
        h.key(KEY_LEFTSHIFT, true);
        h.key(KEY_A, true);
        m.vk_key(vk, KEY_A, true);
        h.roundtrip(&mut m);
        h.key(KEY_A, false);
        m.vk_key(vk, KEY_A, false);
        h.roundtrip(&mut m);
        h.roundtrip(&mut c);
        assert_eq!(
            last_mods(&c),
            Some(SHIFT_MASK),
            "Shift came with the echoed key"
        );
        h.key(KEY_LEFTSHIFT, false);
        m.side.vks[vk].destroy();
        m.release_grab(0);
        m.destroy_input_method(0);
        h.roundtrip(&mut m);
        h.roundtrip(&mut c);
        assert_eq!(
            last_mods(&c),
            Some(0),
            "Shift up once the input method is gone"
        );
    }

    #[test]
    fn a_virtual_keyboard_that_goes_with_ctrl_locked_leaves_the_keyboard_unlocked() {
        const KEY_NUMLOCK: u32 = 69;
        let (mut h, _c, _) = focused_client();
        let (_, index) = h.state.xkb_mask().expect("the seat's mask");
        let (ctrl, num) = (1 << index[2], 1 << index[4]);
        tap(&mut h, KEY_NUMLOCK);
        let locked = |h: &mut Harness| h.state.xkb_mask().unwrap().0.locked;
        assert_eq!(locked(&mut h), num, "Num Lock is on");
        let mut v = h.connect();
        let vk = v.virtual_keyboard();
        v.vk_modifiers(vk, ctrl, ctrl, num | ctrl);
        h.roundtrip(&mut v);
        assert_eq!(
            locked(&mut h),
            num | ctrl,
            "the virtual keyboard locked Ctrl"
        );
        v.side.vks[vk].destroy();
        h.roundtrip(&mut v);
        let (mask, _) = h.state.xkb_mask().unwrap();
        assert_eq!(
            (mask.depressed, mask.latched, mask.locked),
            (0, 0, num),
            "only Num Lock stays"
        );
        let mods = h.state.seat.get_keyboard().unwrap().modifier_state();
        assert!(!mods.ctrl && mods.num_lock);
    }

    #[test]
    fn a_virtual_keyboards_own_keymap_gives_way_to_the_seats_keys() {
        use smithay::input::keyboard::xkb;
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let german = xkb::Keymap::new_from_names(&ctx, "evdev", "pc105", "de", "", None, 0)
            .expect("the de layout")
            .get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        let (mut h, mut c, _) = focused_client();
        let seat = h.state.keymap_text().expect("the seat's keymap");
        let mut v = h.connect();
        let vk = v.virtual_keyboard_with(&german);
        h.roundtrip(&mut v);
        v.vk_key(vk, KEY_B, true);
        v.vk_key(vk, KEY_B, false);
        h.roundtrip(&mut v);
        h.roundtrip(&mut c);
        let typed = h.state.keymap_text().expect("the keymap in force");
        assert_ne!(typed, seat, "the virtual keyboard's keymap is in force");
        assert_eq!(c.side.keymap_text(), typed, "the window got it");
        assert_eq!(c.side.keys, [(KEY_B, true), (KEY_B, false)]);

        tap(&mut h, KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(
            h.state.keymap_text().as_deref(),
            Some(&*seat),
            "the seat's keymap is back"
        );
        assert_eq!(c.side.keymap_text(), seat, "the window got it back");
        assert_eq!(
            c.side.keys[2..],
            [(KEY_A, true), (KEY_A, false)],
            "the seat's key types after it"
        );
    }

    #[test]
    fn the_seats_keymap_comes_back_on_the_layout_it_left() {
        use smithay::input::keyboard::xkb;
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let french = xkb::Keymap::new_from_names(&ctx, "evdev", "pc105", "fr", "", None, 0)
            .expect("the fr layout")
            .get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        let (mut h, mut c) = Harness::on_second_layout();
        let mut v = h.connect();
        let vk = v.virtual_keyboard_with(&french);
        h.roundtrip(&mut v);
        v.vk_key(vk, KEY_B, true);
        v.vk_key(vk, KEY_B, false);
        h.roundtrip(&mut v);
        tap(&mut h, KEY_A);
        assert_eq!(
            h.layout_heard(&mut c),
            (1, 1, 1),
            "de, and the client hears it"
        );
    }

    /// `[keyboard]` `keys` with a focused window and a grabbing input method that has a virtual
    /// keyboard.
    fn echoing_input_method(keys: &str) -> (Harness, TestClient, TestClient, usize) {
        let config = crate::config::Config::parse(&format!("[keyboard]\n{keys}\n")).unwrap();
        let mut h = Harness::with_config(config);
        h.state.apply_keyboard();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let mut m = h.grabbing_input_method();
        let vk = m.virtual_keyboard();
        h.roundtrip(&mut m);
        (h, c, m, vk)
    }

    #[test]
    fn an_input_methods_echo_leaves_the_layout_the_keys_switched_to() {
        const KEY_LEFTALT: u32 = 56;
        for options in ["", "grp:alt_shift_toggle"] {
            let (mut h, mut c, mut m, vk) =
                echoing_input_method(&format!("layout = \"us,de\"\noptions = \"{options}\""));
            for to in [1, 0] {
                for (code, down) in [
                    (KEY_LEFTSHIFT, true),
                    (KEY_LEFTALT, true),
                    (KEY_LEFTALT, false),
                    (KEY_LEFTSHIFT, false),
                ] {
                    let group = m.side.ims[0].grab_group;
                    h.key(code, down);
                    let mods = h.state.xkb_mask().unwrap().0.depressed;
                    m.vk_key(vk, code, down);
                    m.side.vks[vk].modifiers(mods, 0, 0, group);
                    h.roundtrip(&mut m);
                }
                let case = format!("options {options:?} to {to}");
                assert_eq!(h.layout_heard(&mut c), (to, to, to), "{case}");
                assert_eq!(m.side.ims[0].grab_group, to, "{case}: the grab hears it");
                assert_eq!(h.state.xkb_mask().unwrap().0.depressed, 0, "{case}");
            }
        }
    }

    #[test]
    fn an_input_methods_echo_does_not_lock_a_layout_held_by_a_key() {
        const KEY_RIGHTALT: u32 = 100;
        let (mut h, mut c, mut m, vk) =
            echoing_input_method("layout = \"us,de\"\noptions = \"grp:switch\"");
        for (down, group) in [(true, 1), (false, 0)] {
            h.key(KEY_RIGHTALT, down);
            m.vk_key(vk, KEY_RIGHTALT, down);
            h.roundtrip(&mut m);
            let heard = m.side.ims[0].grab_group;
            m.side.vks[vk].modifiers(0, 0, 0, heard);
            h.roundtrip(&mut m);
            assert_eq!(h.layout_heard(&mut c), (group, group, group), "down {down}");
        }
    }

    #[test]
    fn the_input_methods_grab_hears_a_layout_picked_without_a_key() {
        let (mut h, _c, mut m, _) = echoing_input_method("layout = \"us,de\"");
        h.state.pick_layout(1);
        h.roundtrip(&mut m);
        assert_eq!(m.side.ims[0].grab_group, 1);
    }

    #[test]
    fn a_virtual_keyboards_held_ctrl_goes_and_the_layout_stays() {
        let (mut h, mut c) = Harness::on_second_layout();
        let (_, index) = h.state.xkb_mask().expect("the seat's mask");
        let ctrl = 1 << index[2];
        let mut v = h.connect();
        let vk = v.virtual_keyboard();
        v.side.vks[vk].modifiers(ctrl, 0, 0, 1);
        h.roundtrip(&mut v);
        v.side.vks[vk].destroy();
        h.roundtrip(&mut v);
        assert_eq!(h.state.xkb_mask().unwrap().0.depressed, 0, "Ctrl is let go");
        assert_eq!(
            h.layout_heard(&mut c),
            (1, 1, 1),
            "de, and the client hears it"
        );
    }

    #[test]
    fn the_lock_lets_go_of_the_keys_and_modifiers_a_virtual_keyboard_holds() {
        const KEY_LEFTMETA: u32 = 125;
        let (mut h, _c, _) = focused_client();
        let (_, index) = h.state.xkb_mask().expect("the seat's mask");
        let (shift, logo) = (1 << index[0], 1 << index[6]);
        let mut v = h.connect();
        let keys = v.virtual_keyboard();
        let mods = v.virtual_keyboard();
        h.roundtrip(&mut v);
        v.vk_key(keys, KEY_LEFTMETA, true);
        // A modifiers request sets the whole mask, so it keeps the held Super.
        v.vk_modifiers(mods, logo, shift, 0);
        h.roundtrip(&mut v);
        let kb = h.state.seat.get_keyboard().expect("keyboard");
        assert!(kb.modifier_state().logo, "Super is down");
        assert_eq!(
            h.state.xkb_mask().unwrap().0.latched,
            shift,
            "Shift is latched"
        );
        crate::lockview::lock(&mut h.state);
        assert!(kb.pressed_keys().is_empty(), "no key is held");
        let (mask, _) = h.state.xkb_mask().unwrap();
        assert_eq!(
            (mask.depressed, mask.latched, mask.locked),
            (0, 0, 0),
            "no modifier is set"
        );
    }
}

#[cfg(test)]
mod compose_tests {
    use crate::harness::{Harness, ImHeard, TestClient};
    use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
        ContentHint, ContentPurpose,
    };

    const KEY_ENTER: u32 = 28;
    const KEY_LEFTCTRL: u32 = 29;
    const KEY_A: u32 = 30;
    const KEY_LEFTSHIFT: u32 = 42;
    const KEY_X: u32 = 45;
    const KEY_B: u32 = 48;
    const KEY_LEFTALT: u32 = 56;
    const KEY_LEFTMETA: u32 = 125;

    /// A focused window whose client made a text input, under a table where a then b is "é".
    fn window() -> (Harness, TestClient) {
        window_of(Harness::connect)
    }

    fn window_of(connect: impl FnOnce(&mut Harness) -> TestClient) -> (Harness, TestClient) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.compose = Some(crate::compose::table_of("<a> <b> : \"é\" eacute\n"));
        let mut c = connect(&mut h);
        c.text_input();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.state.focus_window(t.id);
        h.roundtrip(&mut c);
        (h, c)
    }

    fn enable(h: &mut Harness, c: &mut TestClient) {
        c.side.text_inputs[0].enable();
        c.side.text_inputs[0].commit();
        h.roundtrip(c);
    }

    fn tap(h: &mut Harness, c: &mut TestClient, keys: &[u32]) {
        for &k in keys {
            h.key(k, true);
            h.key(k, false);
        }
        h.roundtrip(c);
    }

    #[test]
    fn with_no_input_method_a_sequence_types_its_text_into_the_clients_text_input() {
        let (mut h, mut c) = window();
        assert!(c.side.text_input_entered[0], "entered with the keyboard");
        enable(&mut h, &mut c);
        c.side.keys.clear();
        tap(&mut h, &mut c, &[KEY_A, KEY_LEFTSHIFT, KEY_B]);
        assert_eq!(c.side.text_commits, ["é"]);
        assert_eq!(
            c.side.keys,
            [(KEY_LEFTSHIFT, true), (KEY_LEFTSHIFT, false)],
            "the sequence's own keys stay out of the client, down and up"
        );
        c.side.keys.clear();
        tap(&mut h, &mut c, &[KEY_B]);
        assert_eq!(c.side.keys, [(KEY_B, true), (KEY_B, false)]);
        assert_eq!(c.side.text_commits, ["é"]);
    }

    #[test]
    fn a_key_that_fits_no_sequence_reaches_the_client() {
        let (mut h, mut c) = window();
        enable(&mut h, &mut c);
        c.side.keys.clear();
        tap(&mut h, &mut c, &[KEY_A, KEY_ENTER]);
        assert_eq!(c.side.keys, [(KEY_ENTER, true), (KEY_ENTER, false)]);
        assert_eq!(c.side.text_commits, ["a"], "the key it broke types first");
    }

    #[test]
    fn a_window_that_locks_or_confines_the_pointer_hears_every_key() {
        for locks in [true, false] {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            h.state.compose = Some(crate::compose::table_of("<a> <b> : \"é\" eacute\n"));
            let mut c = h.connect();
            c.text_input();
            let t = h.map_toplevel(&mut c, "test.game", 300, 200);
            enable(&mut h, &mut c);
            let (x, y) = h.state.win(t.id).unwrap().surface_origin();
            h.pointer_to(f64::from(x + 50), f64::from(y + 50));
            if locks {
                h.lock_pointer(&mut c, t, false, (50.0, 50.0));
            } else {
                h.confine_pointer(&mut c, t);
            }
            h.state.refresh_constraint();
            assert!(h.state.keys_go_to_a_constrained_pointer(), "locks: {locks}");
            c.side.keys.clear();
            tap(&mut h, &mut c, &[KEY_A, KEY_B]);
            let taps = [KEY_A, KEY_B].map(|k| [(k, true), (k, false)]).concat();
            assert_eq!(c.side.keys, taps, "locks: {locks}");
            assert_eq!(c.side.text_commits, [""; 0], "locks: {locks}");
        }
    }

    #[test]
    fn a_sequence_ends_when_its_window_turns_to_another_field_or_none() {
        for (what, on) in [("another field", true), ("none", false)] {
            let (mut h, mut c) = window();
            enable(&mut h, &mut c);
            tap(&mut h, &mut c, &[KEY_A]);
            if !on {
                c.side.text_inputs[0].disable();
                c.side.text_inputs[0].commit();
                h.roundtrip(&mut c);
            }
            enable(&mut h, &mut c);
            c.side.keys.clear();
            tap(&mut h, &mut c, &[KEY_B]);
            assert_eq!(c.side.keys, [(KEY_B, true), (KEY_B, false)], "{what}");
            assert_eq!(c.side.text_commits, [""; 0], "{what}");
        }
    }

    #[test]
    fn a_caret_that_moves_in_the_field_leaves_the_sequence_alone() {
        let (mut h, mut c) = window();
        enable(&mut h, &mut c);
        tap(&mut h, &mut c, &[KEY_A]);
        c.side.text_inputs[0].set_cursor_rectangle(4, 4, 1, 12);
        c.side.text_inputs[0].commit();
        h.roundtrip(&mut c);
        tap(&mut h, &mut c, &[KEY_B]);
        assert_eq!(c.side.text_commits, ["é"]);
    }

    #[test]
    fn a_key_held_on_another_keyboard_is_no_part_of_a_sequence_and_its_release_is_heard() {
        let (mut h, mut c) = window();
        h.key(KEY_A, true);
        enable(&mut h, &mut c);
        c.side.keys.clear();
        h.key(KEY_A, true);
        h.key(KEY_A, false);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys.last(), Some(&(KEY_A, false)));
        tap(&mut h, &mut c, &[KEY_B]);
        assert_eq!(c.side.text_commits, [""; 0]);
    }

    #[test]
    fn a_chord_goes_to_the_client_past_the_sequence() {
        let (mut h, mut c) = window();
        enable(&mut h, &mut c);
        c.side.keys.clear();
        h.key(KEY_LEFTCTRL, true);
        tap(&mut h, &mut c, &[KEY_A]);
        h.key(KEY_LEFTCTRL, false);
        h.roundtrip(&mut c);
        assert!(c.side.keys.contains(&(KEY_A, true)), "{:?}", c.side.keys);
    }

    /// `held` with X.
    fn chord(h: &mut Harness, c: &mut TestClient, held: u32) {
        h.key(held, true);
        tap(h, c, &[KEY_X]);
        h.key(held, false);
        h.roundtrip(c);
    }

    #[test]
    fn a_shortcut_drops_the_clients_waiting_sequence_and_the_next_letter_is_plain() {
        for held in [KEY_LEFTCTRL, KEY_LEFTALT, KEY_LEFTMETA] {
            let (mut h, mut c) = window();
            enable(&mut h, &mut c);
            tap(&mut h, &mut c, &[KEY_A]);
            c.side.keys.clear();
            chord(&mut h, &mut c, held);
            assert!(c.side.keys.contains(&(KEY_X, true)), "{held}: the shortcut");
            c.side.keys.clear();
            tap(&mut h, &mut c, &[KEY_B]);
            assert_eq!(c.side.keys, [(KEY_B, true), (KEY_B, false)], "{held}");
            assert_eq!(c.side.text_commits, [""; 0], "{held}");
        }
    }

    #[test]
    fn a_modifier_or_a_key_held_since_before_leaves_the_clients_sequence_waiting() {
        let (mut h, mut c) = window();
        enable(&mut h, &mut c);
        h.key(KEY_X, true);
        tap(&mut h, &mut c, &[KEY_A]);
        tap(&mut h, &mut c, &[KEY_LEFTCTRL, KEY_LEFTALT, KEY_LEFTSHIFT]);
        h.key(KEY_LEFTCTRL, true);
        tap(&mut h, &mut c, &[KEY_LEFTSHIFT]);
        h.key(KEY_X, true);
        h.key(KEY_LEFTCTRL, false);
        tap(&mut h, &mut c, &[KEY_B]);
        assert_eq!(c.side.text_commits, ["é"]);
    }

    #[test]
    fn a_shortcut_in_a_clients_password_field_leaves_the_sequence_waiting() {
        let (none, hidden) = (ContentHint::None, ContentHint::HiddenText);
        for (hint, purpose, waits) in [
            (none, ContentPurpose::Password, true),
            (none, ContentPurpose::Pin, true),
            (hidden, ContentPurpose::Normal, true),
            (ContentHint::SensitiveData, ContentPurpose::Normal, false),
        ] {
            let (mut h, mut c) = window();
            c.side.text_inputs[0].enable();
            c.side.text_inputs[0].set_content_type(hint, purpose);
            c.side.text_inputs[0].commit();
            h.roundtrip(&mut c);
            for held in [KEY_LEFTCTRL, KEY_LEFTALT, KEY_LEFTMETA] {
                c.side.text_commits.clear();
                tap(&mut h, &mut c, &[KEY_A]);
                chord(&mut h, &mut c, held);
                tap(&mut h, &mut c, &[KEY_B]);
                let typed = c.side.text_commits == ["é"];
                assert_eq!(typed, waits, "{hint:?} {purpose:?} {held}");
            }
        }
    }

    /// Whether a sequence begun before Ctrl+X still composes after it.
    fn waits_through_a_chord(h: &mut Harness, c: &mut TestClient) -> bool {
        c.side.text_commits.clear();
        tap(h, c, &[KEY_A]);
        chord(h, c, KEY_LEFTCTRL);
        tap(h, c, &[KEY_B]);
        c.side.text_commits == ["é"]
    }

    #[test]
    fn a_second_password_field_whose_kind_goes_unsaid_keeps_the_sequence_waiting() {
        let (mut h, mut c) = window();
        c.side.text_inputs[0].set_content_type(ContentHint::HiddenText, ContentPurpose::Password);
        enable(&mut h, &mut c);
        let ti = &c.side.text_inputs[0];
        ti.disable();
        ti.commit();
        ti.enable();
        ti.set_cursor_rectangle(4, 40, 1, 12);
        ti.commit();
        h.roundtrip(&mut c);
        assert!(waits_through_a_chord(&mut h, &mut c));

        let first = h.state.windows[0].id;
        h.map_toplevel(&mut c, "test.other", 300, 200);
        h.state.focus_window(first);
        h.roundtrip(&mut c);
        enable(&mut h, &mut c);
        assert!(!waits_through_a_chord(&mut h, &mut c), "entered anew");
    }

    #[test]
    fn a_shortcut_in_the_keyrings_prompt_leaves_the_sequence_waiting() {
        let (mut h, mut c) = window_of(|h| h.connect_as(crate::mapfocus::TEST_PROMPTER_PID));
        enable(&mut h, &mut c);
        assert!(waits_through_a_chord(&mut h, &mut c));
    }

    #[test]
    fn a_client_with_no_text_field_at_work_hears_every_key() {
        let (mut h, mut c) = window();
        c.side.keys.clear();
        tap(&mut h, &mut c, &[KEY_A]);
        assert_eq!(c.side.keys, [(KEY_A, true), (KEY_A, false)]);
    }

    #[test]
    fn a_sequence_ends_when_the_keyboard_goes_to_another_window() {
        let (mut h, mut c) = window();
        enable(&mut h, &mut c);
        tap(&mut h, &mut c, &[KEY_A]);
        let first = h.state.windows[0].id;
        h.map_toplevel(&mut c, "test.other", 300, 200);
        h.state.focus_window(first);
        h.roundtrip(&mut c);
        enable(&mut h, &mut c);
        c.side.keys.clear();
        tap(&mut h, &mut c, &[KEY_B]);
        assert_eq!(c.side.keys, [(KEY_B, true), (KEY_B, false)]);
        assert_eq!(c.side.text_commits, [""; 0]);
    }

    /// An on-screen keyboard is an input method that never grabs the keyboard.
    #[test]
    fn an_input_method_composes_once_it_grabs_the_keyboard_and_not_before() {
        let (mut h, mut c) = window();
        let mut m = h.connect();
        m.input_method();
        h.roundtrip(&mut m);
        h.roundtrip(&mut c);
        enable(&mut h, &mut c);
        tap(&mut h, &mut c, &[KEY_A, KEY_B]);
        assert_eq!(c.side.text_commits, ["é"], "no grab: Reprise composes");

        m.grab_keyboard(0);
        h.roundtrip(&mut m);
        tap(&mut h, &mut c, &[KEY_A, KEY_B]);
        h.roundtrip(&mut m);
        assert_eq!(c.side.text_commits, ["é"], "the grab has the keys");
    }

    #[test]
    fn a_sequence_ends_when_an_input_method_grabs_the_keyboard() {
        let (mut h, mut c) = window();
        let mut m = h.connect();
        m.input_method();
        h.roundtrip(&mut m);
        h.roundtrip(&mut c);
        enable(&mut h, &mut c);
        tap(&mut h, &mut c, &[KEY_A]);
        m.grab_keyboard(0);
        h.roundtrip(&mut m);
        tap(&mut h, &mut c, &[KEY_B]);
        m.release_grab(0);
        h.roundtrip(&mut m);
        tap(&mut h, &mut c, &[KEY_B]);
        assert_eq!(c.side.text_commits, [""; 0]);
    }

    #[test]
    fn an_input_method_that_starts_later_serves_the_field_at_once_and_leaves_it_to_reprise() {
        let (mut h, mut c) = window();
        enable(&mut h, &mut c);
        let mut m = h.connect();
        m.input_method();
        h.roundtrip(&mut m);
        h.roundtrip(&mut c);
        assert!(c.side.text_input_entered[0], "entered for it");
        enable(&mut h, &mut c);
        h.roundtrip(&mut m);
        assert!(
            (m.side.ims[0].events).contains(&ImHeard::Activate),
            "{:?}",
            m.side.ims[0].events
        );

        m.destroy_input_method(0);
        h.roundtrip(&mut m);
        h.roundtrip(&mut c);
        assert!(c.side.text_input_entered[0], "entered again without it");
        enable(&mut h, &mut c);
        tap(&mut h, &mut c, &[KEY_A, KEY_B]);
        assert_eq!(c.side.text_commits, ["é"]);
    }

    #[test]
    fn a_text_input_made_while_its_window_has_the_keyboard_is_entered() {
        let (mut h, mut c) = window();
        let late = c.text_input();
        h.roundtrip(&mut c);
        assert!(c.side.text_input_entered[late]);
    }
}
