//! Touchscreens. A finger on a surface whose client bound wl_touch goes to that client as touch, but
//! not under the lock nor while an input capture holds the input. Everywhere else, and while Reprise
//! has the pointer, a finger drives the pointer: the cursor jumps to it and the left button is held
//! until it lifts. Where a held finger opens a menu it waits first (`touchhold`). Only a finger that
//! lands with no other down does that. Fluid desktop with nothing over it: all stir.
//!
//! The client the newest finger down went to may raise a window for a moment after (`activation`),
//! though the surface took no keyboard. Input anywhere else ends it.

use reprisekit::fluid::Source;
use smithay::{
    backend::input::{
        AbsolutePositionEvent, ButtonState, Device, Event, InputBackend, InputTime, TouchEvent,
        TouchSlot,
    },
    input::touch::{
        DownEvent, GrabStartData, MotionEvent, OrientationEvent, ShapeEvent, TouchGrab,
        TouchInnerHandle, UpEvent,
    },
    reexports::{
        wayland_protocols_misc::{
            zwp_input_method_v2::server::zwp_input_method_v2::ZwpInputMethodV2,
            zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
        },
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Serial, Transform},
};

use crate::{
    compositor::State,
    input::{BTN_LEFT, Hit, Interaction},
    popups::Popup,
    textinput::client_has,
    window::WindowId,
    xdnd::PointerFocus,
};

/// The touchscreens and where each finger that is down went.
#[derive(Default)]
pub struct TouchState {
    devices: Vec<Touchscreen>,
    points: Vec<(TouchSlot, Route)>,
    /// Where each stirring finger moved since the last frame.
    stir_moves: Vec<(TouchSlot, Point<f64, Logical>)>,
    /// A client had touch events since the last frame.
    frame_due: bool,
    pub(crate) hold: Option<crate::touchhold::Hold>,
}

struct Touchscreen {
    /// `Device::id`.
    id: String,
    /// The output udev tags it with.
    tagged: Option<String>,
    size: Option<(f64, f64)>,
}

impl TouchState {
    pub fn any_down(&self) -> bool {
        !self.points.is_empty()
    }

    fn set_route(&mut self, slot: TouchSlot, route: Route) {
        if let Some((_, r)) = self.points.iter_mut().find(|(s, _)| *s == slot) {
            *r = route;
        }
    }

    /// A finger drives the pointer and holds its left button.
    pub(crate) fn drives_pointer(&self) -> bool {
        self.points.iter().any(|(_, r)| *r == Route::Pointer)
    }

    /// The hold is over: its finger goes nowhere until it lifts.
    pub(crate) fn ignore_held(&mut self) {
        for (_, r) in &mut self.points {
            if matches!(r, Route::Pointer | Route::Waits) {
                *r = Route::Ignored;
            }
        }
    }
}

/// Where one finger's events go, fixed when it goes down.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    /// To the client surface it went down on; `at` is where it last was, in layout coordinates.
    Client { at: Point<f64, Logical> },
    /// It drives the pointer and holds the left button.
    Pointer,
    /// It drives the pointer once it lifts, moves or has been held (`touchhold`).
    Waits,
    /// It stirs the fluid desktop pane it went down on.
    Stir,
    /// Nowhere, until it lifts.
    Ignored,
}

/// Where a finger landing on `hit` goes when no client takes it: bare desktop stirs while
/// `fluid`, else a `first` finger drives the pointer.
fn desktop_route(fluid: bool, hit: &Hit, first: bool) -> Route {
    match hit {
        Hit::Desktop { index: None } if fluid => Route::Stir,
        _ if first => Route::Pointer,
        _ => Route::Ignored,
    }
}

/// The fluid's name for the finger in `slot`.
fn finger(slot: TouchSlot) -> Source {
    Source::Finger(u32::try_from(i32::from(slot)).unwrap_or(u32::MAX))
}

/// The fluid style changed: stirring fingers go nowhere until they lift.
fn ignore_stirs(
    points: &mut [(TouchSlot, Route)],
    stir_moves: &mut Vec<(TouchSlot, Point<f64, Logical>)>,
) {
    for (_, r) in points.iter_mut() {
        if *r == Route::Stir {
            *r = Route::Ignored;
        }
    }
    stir_moves.clear();
}

/// Which output a device maps to: the first of `wanted` in the layout, else the one built-in panel
/// among `outputs`. None spans the layout.
pub fn target_output<'a>(wanted: &[Option<&str>], outputs: &[&'a str]) -> Option<&'a str> {
    let present = |w: &&str| outputs.iter().copied().find(|o| o == w);
    if let Some(o) = wanted.iter().flatten().find_map(present) {
        return Some(o);
    }
    let mut builtin = outputs.iter().copied().filter(|o| repriseconf::displays::is_built_in(o));
    match (builtin.next(), builtin.next()) {
        (Some(o), None) => Some(o),
        _ => None,
    }
}

/// The only output whose size in mm is within a tenth of the touchscreen's. An output that does not
/// tell its size has 0 by 0.
fn output_of_size<'a>(size: (f64, f64), outputs: &[(&'a str, (i32, i32))]) -> Option<&'a str> {
    let near = |a: f64, b: i32| (a - f64::from(b)).abs() < f64::from(b) / 10.0;
    let mut same = outputs.iter().filter(|(_, (w, h))| near(size.0, *w) && near(size.1, *h));
    match (same.next(), same.next()) {
        (Some((o, _)), None) => Some(o),
        _ => None,
    }
}

/// The seat's touch grab while no other is set: each finger goes to the
/// surface it lands on (Smithay's default holds every later finger on the
/// first one's surface). The first finger swaps in a [`FirstFinger`] grab.
struct EachFinger(GrabStartData<State>);

impl TouchGrab<State> for EachFinger {
    fn down(
        &mut self,
        data: &mut State,
        handle: &mut TouchInnerHandle<'_, State>,
        focus: Option<(PointerFocus, Point<f64, Logical>)>,
        event: &DownEvent,
    ) {
        let to = (focus.as_ref()).and_then(|(f, _)| f.surface()?.client());
        data.pressed_into(to.as_ref(), event.location);
        handle.down(data, focus.clone(), event);
        (data.last_press).heard(to.map(|c| c.id()), event.serial);
        let start = GrabStartData { focus, slot: event.slot, location: event.location };
        handle.set_grab(self, data, event.serial, FirstFinger(EachFinger(start)));
    }

    fn up(&mut self, data: &mut State, handle: &mut TouchInnerHandle<'_, State>, event: &UpEvent) {
        handle.up(data, event);
    }

    fn motion(
        &mut self,
        data: &mut State,
        handle: &mut TouchInnerHandle<'_, State>,
        focus: Option<(PointerFocus, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, focus, event);
    }

    fn frame(&mut self, data: &mut State, handle: &mut TouchInnerHandle<'_, State>) {
        handle.frame(data);
    }

    fn cancel(&mut self, data: &mut State, handle: &mut TouchInnerHandle<'_, State>) {
        handle.cancel(data);
    }

    fn shape(
        &mut self,
        data: &mut State,
        handle: &mut TouchInnerHandle<'_, State>,
        event: &ShapeEvent,
    ) {
        handle.shape(data, event);
    }

    fn orientation(
        &mut self,
        data: &mut State,
        handle: &mut TouchInnerHandle<'_, State>,
        event: &OrientationEvent,
    ) {
        handle.orientation(data, event);
    }

    fn start_data(&self) -> &GrabStartData<State> {
        &self.0
    }

    fn unset(&mut self, _data: &mut State) {}
}

/// The implicit grab of the first finger down: its serial and start data let that finger's client
/// start a drag or a move. Ends when that finger lifts or the clients' touch is cancelled.
pub(crate) struct FirstFinger(EachFinger);

impl TouchGrab<State> for FirstFinger {
    fn down(
        &mut self,
        data: &mut State,
        handle: &mut TouchInnerHandle<'_, State>,
        focus: Option<(PointerFocus, Point<f64, Logical>)>,
        event: &DownEvent,
    ) {
        let to = (focus.as_ref()).and_then(|(f, _)| f.surface()?.client());
        data.pressed_into(to.as_ref(), event.location);
        (data.last_press).heard(to.map(|c| c.id()), event.serial);
        handle.down(data, focus, event);
    }

    fn up(&mut self, data: &mut State, handle: &mut TouchInnerHandle<'_, State>, event: &UpEvent) {
        handle.up(data, event);
        if event.slot == self.0.0.slot {
            handle.unset_grab(self, data);
        }
    }

    fn motion(
        &mut self,
        data: &mut State,
        handle: &mut TouchInnerHandle<'_, State>,
        focus: Option<(PointerFocus, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, focus, event);
    }

    fn frame(&mut self, data: &mut State, handle: &mut TouchInnerHandle<'_, State>) {
        handle.frame(data);
    }

    fn cancel(&mut self, data: &mut State, handle: &mut TouchInnerHandle<'_, State>) {
        handle.cancel(data);
        handle.unset_grab(self, data);
    }

    fn shape(
        &mut self,
        data: &mut State,
        handle: &mut TouchInnerHandle<'_, State>,
        event: &ShapeEvent,
    ) {
        handle.shape(data, event);
    }

    fn orientation(
        &mut self,
        data: &mut State,
        handle: &mut TouchInnerHandle<'_, State>,
        event: &OrientationEvent,
    ) {
        handle.orientation(data, event);
    }

    fn start_data(&self) -> &GrabStartData<State> {
        &self.0.0
    }

    fn unset(&mut self, _data: &mut State) {}
}

/// Hand finger `slot` to the pointer and return where it is. None when it
/// is not on a client or another finger already drives the pointer.
fn hand_to_pointer(
    points: &mut [(TouchSlot, Route)],
    slot: TouchSlot,
) -> Option<Point<f64, Logical>> {
    if points.iter().any(|(_, r)| *r == Route::Pointer) {
        return None;
    }
    let (_, r) = points.iter_mut().find(|(s, _)| *s == slot)?;
    let Route::Client { at } = *r else {
        return None;
    };
    *r = Route::Pointer;
    Some(at)
}

/// The udev property `key` of `device`.
pub(crate) fn udev_property(device: &impl Device, key: &str) -> Option<String> {
    let path = device.syspath()?;
    let dev = smithay::reexports::udev::Device::from_syspath(&path).ok()?;
    dev.property_value(key).map(|v| v.to_string_lossy().into_owned())
}

/// A touchscreen's or a tablet's active area in mm.
pub(crate) fn size_mm(device: &impl Device) -> Option<(f64, f64)> {
    let mm = |key| udev_property(device, key)?.parse().ok();
    mm("ID_INPUT_WIDTH_MM").zip(mm("ID_INPUT_HEIGHT_MM"))
}

impl State {
    /// A new touchscreen: the seat offers wl_touch while one is plugged in.
    pub fn touch_added(&mut self, device: &impl Device) {
        self.devices.touch.devices.push(Touchscreen {
            id: device.id(),
            tagged: udev_property(device, "WL_OUTPUT"),
            size: size_mm(device),
        });
        if self.seat.get_touch().is_none() {
            self.seat.add_touch_with_default_grab(|| {
                Box::new(EachFinger(GrabStartData {
                    focus: None,
                    slot: TouchSlot::default(),
                    location: Point::default(),
                }))
            });
        }
    }

    /// A touchscreen went away: its fingers will not come up now.
    pub fn touch_removed(&mut self, device: &impl Device) {
        let id = device.id();
        let touch = &mut self.devices.touch;
        let Some(i) = touch.devices.iter().position(|d| d.id == id) else {
            return;
        };
        touch.devices.remove(i);
        self.release_all_fingers(InputTime::now());
        if self.devices.touch.devices.is_empty() {
            self.seat.remove_touch();
        }
    }

    /// The layout point a touch event's 0..1 position stands for, on the
    /// output its device maps to (`target_output`).
    fn touch_point<B: InputBackend>(
        &self,
        ev: &impl AbsolutePositionEvent<B>,
    ) -> Point<f64, Logical> {
        let (id, name) = (ev.device().id(), ev.device().name());
        let device = self.devices.touch.devices.iter().find(|d| d.id == id);
        let outputs: Vec<(String, Transform, Rectangle<i32, Logical>)> = self
            .scene
            .outputs()
            .iter()
            .map(|o| (o.name(), o.current_transform(), reprisescene::output_rect(o)))
            .collect();
        let names: Vec<&str> = outputs.iter().map(|(n, ..)| n.as_str()).collect();
        let sizes: Vec<(&str, (i32, i32))> = (self.scene.outputs().iter().zip(&names))
            .map(|(o, n)| (*n, o.physical_properties().size.into()))
            .collect();
        let entry = crate::config::find_touchscreen(&self.config.touchscreens, &name);
        let wanted = [
            entry.and_then(|e| e.output.as_deref()).or(self.config.touchscreen.output.as_deref()),
            device.and_then(|d| d.tagged.as_deref()),
            device.and_then(|d| output_of_size(d.size?, &sizes)),
        ];
        let (transform, area) = target_output(&wanted, &names)
            .and_then(|t| outputs.iter().find(|(n, ..)| n == t))
            .map_or_else(|| (Transform::Normal, self.absolute_area()), |(_, t, r)| (*t, *r));
        let norm = ev.position_transformed((1, 1).into());
        self.zoom_absolute(place(transform, (norm.x, norm.y), area))
    }

    /// Whether a finger may go to a client now: not under the lock, nor while Reprise has the
    /// pointer or a finger waits to drive it.
    pub fn clients_may_have_touch(&self) -> bool {
        !self.console_holds_input()
            && self.interaction == Interaction::Idle
            && Popup::open(self).next().is_none()
            && !self.panels.takes_pointer()
            && !self.pointer().is_grabbed()
            && self.devices.touch.hold.is_none()
    }

    /// Focus what a click, tap or pen press on `surface` lands on. False when
    /// a modal dialog the window owns came up instead, which takes the press.
    pub fn focus_for_press(&mut self, surface: &WlSurface, window: Option<WindowId>) -> bool {
        // Xwayland gets the press on its own windows.
        if !self.is_x11(surface) {
            crate::xwayland::menus::dismiss(self);
        }
        let Some(w) = window else {
            // An on-screen keyboard types on into the reply.
            if !client_has::<ZwpInputMethodV2>(self, surface)
                && !client_has::<ZwpVirtualKeyboardV1>(self, surface)
            {
                crate::notifyview::blur(self);
            }
            crate::layer::press(self, surface);
            return true;
        };
        crate::notifyview::blur(self);
        if self.focuses_on_press(w) {
            self.focus_window(w);
        }
        // A middle click pastes what the window was offered before it.
        self.follow_client_keyboard();
        self.modal_target(w) == w
    }

    /// A client asks to move or size its window from the touch it holds on `surface`: whether
    /// `serial` is that touch's down (`FirstFinger`). The finger then drives the pointer and the
    /// clients' touch is cancelled; the finger's lift ends the move or size.
    pub fn take_for_grab(&mut self, surface: &WlSurface, serial: Serial) -> bool {
        let Some(touch) = self.seat.get_touch() else {
            return false;
        };
        let Some(start) = touch.grab_start_data().filter(|_| touch.has_grab(serial)) else {
            return false;
        };
        let theirs = (start.focus.as_ref().and_then(|(f, _)| f.surface()))
            .is_some_and(|f| f.id().same_client_as(&surface.id()));
        if !theirs || self.inputproto.gated() {
            return false;
        }
        let Some(at) = hand_to_pointer(&mut self.devices.touch.points, start.slot) else {
            return false;
        };
        let time = InputTime::now();
        // Smithay cancels only points that had an event since the last frame.
        touch.motion(self, None, &MotionEvent { slot: start.slot, location: at, time });
        self.cancel_client_touch(time);
        self.pointer_to(at, time);
        true
    }

    /// Where finger `slot`, down on a client, last was.
    pub(crate) fn client_finger_at(&self, slot: TouchSlot) -> Option<Point<f64, Logical>> {
        match self.route(slot)? {
            Route::Client { at } => Some(at),
            _ => None,
        }
    }

    fn route(&self, slot: TouchSlot) -> Option<Route> {
        self.devices.touch.points.iter().find(|(s, _)| *s == slot).map(|&(_, r)| r)
    }

    pub(crate) fn accepts_touch(&self, surface: &WlSurface) -> bool {
        let Some(touch) = self.seat.get_touch() else {
            return false;
        };
        self.dh.get_client(surface.id()).is_ok_and(|c| touch.client_touch(&c).next().is_some())
    }

    fn touch_button(&mut self, pressed: bool, time: InputTime) {
        let state = if pressed { ButtonState::Pressed } else { ButtonState::Released };
        if pressed
            && let Hit::Surface { window: Some(w), .. } = self.scene_hit(self.pointer_location())
        {
            self.tell_finger_presses(w);
        }
        self.handle_button(BTN_LEFT, state, time);
        crate::access::touch(self);
    }

    /// A finger went down. One that woke the screen gets no route, so its motion and up reach
    /// nothing either (`wake`).
    pub fn touch_down<B: InputBackend>(&mut self, ev: &B::TouchDownEvent) {
        let slot = ev.slot();
        if self.route(slot).is_some() || crate::wake::swallows_step(self) {
            return;
        }
        self.flush_stirs();
        let pos = self.touch_point(ev);
        let time = Event::time(ev);
        let first = (self.devices.touch.points.iter()).all(|(_, r)| *r == Route::Stir);
        self.last_press.end();
        // Under a capture the input belongs to the other machine.
        let hit = if self.inputproto.gated() { Hit::Nothing } else { self.scene_hit(pos) };
        let r = match hit {
            Hit::Surface { surface, origin, window }
                if self.clients_may_have_touch() && self.accepts_touch(&surface) =>
            {
                // Counted before the focus, as a click is: a finger on a window under its modal
                // dialog reaches no grab.
                self.pressed_into(surface.client().as_ref(), pos);
                // Every finger focuses as a click does, so a window under a
                // modal dialog brings the dialog up and gets nothing.
                if self.consent_refuses_down(pos) || !self.focus_for_press(&surface, window) {
                    Route::Ignored
                } else if let Some(touch) = self.seat.get_touch() {
                    // A touch drag's grab keeps a down from every client, so no frame is due.
                    let heard = self.drag_finger().is_none();
                    touch.down(
                        self,
                        Some((surface.into(), origin)),
                        &DownEvent {
                            slot,
                            location: pos,
                            serial: SERIAL_COUNTER.next_serial(),
                            time,
                        },
                    );
                    self.devices.touch.frame_due |= heard;
                    Route::Client { at: pos }
                } else {
                    Route::Ignored
                }
            }
            _ => {
                // The pointer may stir already, a finger that drives it too.
                let bare = self.clients_may_have_touch()
                    || self.interaction == Interaction::Stir && !self.console_locked();
                let fluid = bare && self.stir_takes(pos);
                let route = desktop_route(fluid, &hit, first && !self.inputproto.gated());
                if route == Route::Stir {
                    self.stir_down(finger(slot), pos);
                } else if route == Route::Pointer {
                    if self.hold_begin(pos) {
                        self.devices.touch.points.push((slot, Route::Waits));
                        return;
                    }
                    self.pointer_to(pos, time);
                    self.touch_button(true, time);
                }
                route
            }
        };
        self.devices.touch.points.push((slot, r));
    }

    pub fn touch_motion<B: InputBackend>(&mut self, ev: &B::TouchMotionEvent) {
        let slot = ev.slot();
        match self.route(slot) {
            Some(Route::Client { .. }) => {
                if self.inputproto.gated() {
                    return;
                }
                let pos = self.touch_point(ev);
                self.devices.touch.set_route(slot, Route::Client { at: pos });
                let heard = self.client_touch_motion(slot, pos, Event::time(ev));
                self.devices.touch.frame_due |= heard;
            }
            Some(Route::Pointer) => {
                let pos = self.touch_point(ev);
                if self.hold_moved(pos) {
                    self.hold_end();
                }
                self.pointer_to(pos, Event::time(ev));
            }
            Some(Route::Waits) => {
                let (pos, time) = (self.touch_point(ev), Event::time(ev));
                if !self.hold_moved(pos) {
                    return;
                }
                let from = self.hold_end();
                let route = if from.is_some() { Route::Pointer } else { Route::Ignored };
                self.devices.touch.set_route(slot, route);
                if let Some(from) = from {
                    self.pointer_to(from, time);
                    self.touch_button(true, time);
                    self.pointer_to(pos, time);
                }
            }
            Some(Route::Stir) => {
                let pos = self.touch_point(ev);
                let moves = &mut self.devices.touch.stir_moves;
                match moves.iter_mut().find(|(s, _)| *s == slot) {
                    Some((_, at)) => *at = pos,
                    None => moves.push((slot, pos)),
                }
            }
            Some(Route::Ignored) | None => {}
        }
    }

    pub fn touch_up<B: InputBackend>(&mut self, ev: &B::TouchUpEvent) {
        self.finger_up(ev.slot(), Event::time(ev));
    }

    fn finger_up(&mut self, slot: TouchSlot, time: InputTime) {
        self.flush_stirs();
        let points = &mut self.devices.touch.points;
        let Some(i) = points.iter().position(|(s, _)| *s == slot) else {
            return;
        };
        match points.remove(i).1 {
            Route::Client { at } => {
                if self.drag_finger() == Some(slot) {
                    self.drag_refocus_before_drop(time);
                }
                // An X11 program drops at its button's release, which it hears before the drag's
                // end takes the window it drops on away.
                self.x11_drag_pointer(slot, at, time);
                self.x11_drag_release(slot, at, time);
                if let Some(touch) = self.seat.get_touch() {
                    touch.up(self, &UpEvent { slot, serial: SERIAL_COUNTER.next_serial(), time });
                    self.devices.touch.frame_due = true;
                }
            }
            Route::Pointer => {
                self.hold_end();
                self.touch_button(false, time)
            }
            Route::Waits => {
                if let Some(at) = self.hold_end() {
                    self.pointer_to(at, time);
                    self.touch_button(true, time);
                    self.touch_button(false, time);
                }
            }
            Route::Stir => self.stir_up(finger(slot)),
            Route::Ignored => {}
        }
    }

    pub fn touch_cancel<B: InputBackend>(&mut self, ev: &B::TouchCancelEvent) {
        self.finger_cancelled(ev.slot(), Event::time(ev));
    }

    /// libinput gave up on a finger (a palm, say). The clients hear their sequences are cancelled;
    /// the pointer's button comes up, after cancelling a drag the finger held.
    fn finger_cancelled(&mut self, slot: TouchSlot, time: InputTime) {
        match self.route(slot) {
            Some(Route::Client { .. }) => {
                self.cancel_client_touch(time);
                self.devices.touch.points.retain(|(s, _)| *s != slot);
                return;
            }
            Some(Route::Stir) => {
                self.drop_stir(slot);
                self.devices.touch.points.retain(|(s, _)| *s != slot);
                return;
            }
            Some(Route::Waits) => {
                self.hold_end();
                self.devices.touch.points.retain(|(s, _)| *s != slot);
                return;
            }
            Some(Route::Pointer) if self.drag_running() => self.cancel_drag(),
            Some(Route::Pointer)
                if matches!(self.interaction, Interaction::StartRowDrag { .. }) =>
            {
                self.cancel_interaction();
            }
            Some(Route::Pointer) => {
                self.overview_cancel_press();
                self.drag_view_cancel();
            }
            _ => {}
        }
        self.finger_up(slot, time);
    }

    /// [`State::cancel_client_touch`] unless no client has a finger, at which Smithay warns.
    pub(crate) fn end_client_touch(&mut self, time: InputTime) {
        if self.devices.touch.points.iter().any(|(_, r)| matches!(r, Route::Client { .. })) {
            self.cancel_client_touch(time);
        }
    }

    /// Cancel what every client has of touch: its other fingers go nowhere
    /// until they lift. Smithay cancels only points that had an event since
    /// the last frame, so each client point first gets a motion where it is.
    pub(crate) fn cancel_client_touch(&mut self, time: InputTime) {
        let Some(touch) = self.seat.get_touch() else {
            return;
        };
        let clients: Vec<(TouchSlot, Point<f64, Logical>)> = self
            .devices
            .touch
            .points
            .iter()
            .filter_map(|&(s, r)| match r {
                Route::Client { at } => Some((s, at)),
                _ => None,
            })
            .collect();
        for &(slot, at) in &clients {
            let at = self.x11_drag_aside(slot, time).unwrap_or(at);
            touch.motion(self, None, &MotionEvent { slot, location: at, time });
        }
        touch.cancel(self);
        for &(slot, at) in &clients {
            self.x11_drag_release(slot, at, time);
        }
        self.devices.touch.frame_due = false;
        for (_, r) in self.devices.touch.points.iter_mut() {
            if matches!(r, Route::Client { .. }) {
                *r = Route::Ignored;
            }
        }
    }

    /// The end of a set of touch events: clients that had some get their frame.
    pub fn touch_frame(&mut self) {
        self.flush_stirs();
        if !std::mem::take(&mut self.devices.touch.frame_due) {
            return;
        }
        if let Some(touch) = self.seat.get_touch() {
            touch.frame(self);
        }
    }

    /// Every finger is gone at once (its device was unplugged).
    fn release_all_fingers(&mut self, time: InputTime) {
        self.end_client_touch(time);
        self.hold_end();
        let points = &mut self.devices.touch.points;
        let stirring: Vec<TouchSlot> =
            (points.iter()).filter(|(_, r)| *r == Route::Stir).map(|(s, _)| *s).collect();
        points.retain(|(_, r)| !matches!(r, Route::Stir | Route::Waits));
        for slot in stirring {
            self.drop_stir(slot);
        }
        let slots: Vec<TouchSlot> = self.devices.touch.points.iter().map(|(s, _)| *s).collect();
        for slot in slots {
            self.finger_up(slot, time);
        }
        self.touch_frame();
    }

    /// The stirring fingers' moves since the last frame reach the fluid together, so a twist
    /// sees both fingers of one frame. Also runs on a down or up, for devices without frames.
    fn flush_stirs(&mut self) {
        for (slot, at) in std::mem::take(&mut self.devices.touch.stir_moves) {
            self.stir_move(finger(slot), at);
        }
    }

    /// Finger `slot` stops stirring without a tap or flick.
    fn drop_stir(&mut self, slot: TouchSlot) {
        self.devices.touch.stir_moves.retain(|(s, _)| *s != slot);
        self.stir_cancel(finger(slot));
    }

    /// The fluid style changed (`water_configured`): stirring fingers stop until they lift.
    pub fn ignore_stirring_fingers(&mut self) {
        let touch = &mut self.devices.touch;
        ignore_stirs(&mut touch.points, &mut touch.stir_moves);
    }
}

/// The point in `area` that a device's 0..1 position `norm` stands for on an
/// output with `transform`. The device reports in the panel's native axes, which
/// the transform turns into the output's logical ones.
pub(crate) fn place(
    transform: Transform,
    norm: (f64, f64),
    area: Rectangle<i32, Logical>,
) -> Point<f64, Logical> {
    let p = transform.transform_point_in(Point::<f64, Logical>::from(norm), &(1.0, 1.0).into());
    let size = area.size.to_f64();
    Point::from((p.x * size.w, p.y * size.h)) + area.loc.to_f64()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;
    use crate::raster::Rect;
    use crate::screenshot::Take;

    fn slot(n: u32) -> TouchSlot {
        TouchSlot::from(Some(n))
    }

    fn client(x: f64) -> Route {
        Route::Client { at: Point::from((x, 5.0)) }
    }

    #[test]
    fn a_device_position_lands_in_the_output_logical_axes() {
        let area = Rectangle::new((1920, 0).into(), (1080, 1920).into());
        let at = |t, norm| {
            let p = place(t, norm, area);
            (p.x, p.y)
        };
        assert_eq!(at(Transform::Normal, (0.25, 0.1)), (2190.0, 192.0));
        // The panel's native top-left is where a 90 output draws its logical top-right.
        assert_eq!(at(Transform::_90, (0.0, 0.0)), (3000.0, 0.0));
        assert_eq!(at(Transform::_90, (0.25, 0.1)), (2892.0, 480.0));
        assert_eq!(at(Transform::Flipped180, (0.25, 0.1)), (2190.0, 1728.0));
    }

    #[test]
    fn a_title_bar_touch_hands_its_finger_to_the_pointer() {
        let mut points = vec![(slot(0), client(10.0)), (slot(1), client(20.0))];
        assert_eq!(
            hand_to_pointer(&mut points, slot(1)),
            Some(Point::from((20.0, 5.0))),
            "the move starts where the finger is"
        );
        assert_eq!(points[1].1, Route::Pointer);
        assert_eq!(points[0].1, client(10.0));
        assert_eq!(hand_to_pointer(&mut points, slot(0)), None, "one finger drives the pointer");
        assert_eq!(points[0].1, client(10.0));
        let mut points = vec![(slot(0), Route::Ignored)];
        assert_eq!(hand_to_pointer(&mut points, slot(0)), None, "not on a client");
        assert_eq!(hand_to_pointer(&mut points, slot(3)), None, "no such finger");
    }

    #[test]
    fn a_finger_on_the_desktop_stirs_the_fluid_or_drives_the_pointer() {
        let (bare, icon) = (Hit::Desktop { index: None }, Hit::Desktop { index: Some(0) });
        for (fluid, hit, first, route) in [
            (true, &bare, true, Route::Stir),
            (true, &bare, false, Route::Stir),
            (true, &icon, true, Route::Pointer),
            (true, &icon, false, Route::Ignored),
            (true, &Hit::Nothing, true, Route::Pointer),
            (false, &bare, true, Route::Pointer),
            (false, &bare, false, Route::Ignored),
        ] {
            let got = desktop_route(fluid, hit, first);
            assert_eq!(got, route, "fluid {fluid}, {hit:?}, first {first}");
        }
    }

    #[test]
    fn gl_a_finger_stirs_a_liquid_wallpaper_only_where_nothing_lies_over_the_desktop() {
        let mut h = Harness::with_toml("[wallpaper]\nwater = \"ink\"\n");
        h.output("TEST-1", 1024, 768);
        h.add_touchscreen();
        let mut renderer = reprisefx::headless::renderer();
        h.state.water.fluid_fx(&mut renderer).expect("the fluid's shaders");
        let stirs = |h: &Harness, n| h.state.route(slot(n)) == Some(Route::Stir);
        h.finger_down(0, 300.0, 300.0);
        assert!(stirs(&h, 0));
        h.finger_up(0);

        h.state.open_desktop_menu((300, 300));
        h.finger_down(0, 700.0, 600.0);
        assert!(h.state.menus.is_empty(), "a tap beside a menu closes it");
        h.finger_down(1, 600.0, 600.0);
        assert!(stirs(&h, 1), "a finger beside the pointer's stir");
        h.finger_up(1);
        h.finger_up(0);

        h.state.open_region(false);
        h.finger_down(0, 100.0, 100.0);
        h.finger_to(0, 300.0, 200.0);
        h.finger_up(0);
        assert_eq!(h.state.shots.taken, [Take::Area(Rect::new(100, 100, 200, 100))]);
    }

    #[test]
    fn style_change_ignores_stirring_fingers() {
        let mut points =
            vec![(slot(0), Route::Stir), (slot(1), client(20.0)), (slot(2), Route::Stir)];
        let mut moved =
            vec![(slot(0), Point::from((1.0, 2.0))), (slot(2), Point::from((3.0, 4.0)))];
        ignore_stirs(&mut points, &mut moved);
        assert_eq!(points[0].1, Route::Ignored);
        assert_eq!(points[1].1, client(20.0));
        assert_eq!(points[2].1, Route::Ignored);
        assert!(moved.is_empty(), "no buffered motion reaches the fluid");
    }

    #[test]
    fn a_finger_drives_no_pointer_while_a_program_captures_the_input() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.add_touchscreen();
        let from = h.state.pointer_location();
        let capture = h.state.inputproto.capture.next_id();
        h.state.inputproto.capture.active =
            Some(crate::inputcapture::Active { capture, activation_id: 1 });
        h.finger_down(0, 200.0, 200.0);
        assert_eq!(h.state.pointer_location(), from);
        h.finger_up(0);
        h.state.inputproto.capture.active = None;
        h.tap(200.0, 200.0);
        assert_eq!(h.state.pointer_location(), Point::from((200.0, 200.0)));
    }

    #[test]
    fn a_slot_without_an_id_is_its_own_finger() {
        assert_eq!(finger(slot(3)), Source::Finger(3));
        assert_eq!(finger(TouchSlot::from(None)), Source::Finger(u32::MAX));
    }

    #[test]
    fn the_first_wanted_output_that_is_present_wins() {
        for (wanted, outputs, want, what) in [
            ([Some("DP-1"), Some("eDP-1")], &["eDP-1", "DP-1"][..], Some("DP-1"), "the first"),
            ([Some("HDMI-A-1"), Some("DP-1")], &["eDP-1", "DP-1"], Some("DP-1"), "it is absent"),
            ([None, Some("DP-1")], &["eDP-1", "DP-1"], Some("DP-1"), "the second"),
            ([None, None], &["eDP-1", "DP-1"], Some("eDP-1"), "a lone laptop panel"),
            ([None, Some("DP-9")], &["DP-1", "LVDS-1"], Some("LVDS-1"), "none is there"),
            ([None, None], &["DP-1", "HDMI-A-1"], None, "the whole layout"),
            ([None, None], &["eDP-1", "eDP-2"], None, "two panels"),
            ([None, None], &[], None, "no output"),
        ] {
            assert_eq!(target_output(&wanted, outputs), want, "{what}");
        }
    }

    #[test]
    fn a_touchscreen_lies_on_the_only_output_of_its_size() {
        let (panel, monitor) = (("eDP-1", (309, 174)), ("DP-1", (527, 296)));
        for (size, outputs, want, what) in [
            ((531.0, 298.0), &[panel, monitor][..], Some("DP-1"), "the monitor's"),
            ((309.0, 173.0), &[panel, monitor], Some("eDP-1"), "the laptop's own"),
            ((531.0, 298.0), &[monitor, ("DP-2", (531, 299))], None, "two of one size"),
            ((531.0, 330.0), &[panel, monitor], None, "another shape"),
            ((0.0, 0.0), &[("DP-1", (0, 0))], None, "neither tells its size"),
        ] {
            assert_eq!(output_of_size(size, outputs), want, "{what}");
        }
    }

    #[test]
    fn each_touchscreen_lands_on_its_own_output() {
        let mut h = Harness::with_toml(
            "[touchscreen]\noutput = \"TEST-1\"\n\n[[touchscreens]]\nname = \"test Touch*\"\noutput = \"TEST-2\"\n",
        );
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        h.add_touchscreen();
        h.tap(0.0, 0.0);
        assert_eq!(h.state.pointer_location(), Point::from((1024.0, 0.0)));
    }
}
