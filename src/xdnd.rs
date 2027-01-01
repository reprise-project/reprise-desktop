//! The seat's pointer and touch focus, and drag and drop with X11 programs.
//!
//! As a drag target ([`DndFocus`]) [`PointerFocus`] speaks XDND to X11 windows and
//! `wl_data_device` to other clients, handing both the drag's [`DragSource`].
//!
//! An X11 drag is started by the X11 window manager under its own grab. When that grab first offers
//! the drag to a target, Reprise takes it up ([`State::x11_drag_started`]) and routes motion,
//! cursor, keys and drops as for any other drag (`dnd`). Its source is wrapped like a client's
//! ([`crate::dnd::Origin::X11`]). Over Reprise's drawing the focus is [`PointerFocus::Reprise`],
//! whose offer holds when Reprise takes the drop. An X11 drag over its own program's windows stays
//! that program's.

use reprisebus::mutex::lock;
use std::{
    borrow::Cow,
    fmt,
    sync::{Arc, Mutex, MutexGuard},
};

use smithay::{
    backend::input::InputTime,
    input::{
        Seat,
        dnd::{DndFocus, OfferData, Source},
        pointer::{
            AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent,
            GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent,
            GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent, MotionEvent,
            PointerTarget, RelativeMotionEvent,
        },
        touch::{
            DownEvent, FrameMarker, MotionEvent as TouchMotion, OrientationEvent, ShapeEvent,
            TouchTarget, UpEvent,
        },
    },
    reexports::wayland_server::{DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    utils::{IsAlive, Logical, Point, SERIAL_COUNTER, Serial},
    wayland::{seat::WaylandFocus, selection::data_device::WlOfferData},
    xwayland::{X11Surface, XWaylandClientData, xwm::XwmOfferData},
};

use crate::{
    compositor::State,
    dnd::DragSource,
    xwayland::{Asked, census::Owner::Xdnd},
};

#[derive(Clone, Debug, PartialEq)]
pub enum PointerFocus {
    Surface(WlSurface),
    /// Reprise's own drawing, as the target of an X11 program's drag. Only a drag's grab is
    /// handed it; neither pointer nor touch is ever focused on it.
    Reprise,
}

impl PointerFocus {
    pub fn surface(&self) -> Option<&WlSurface> {
        match self {
            PointerFocus::Surface(s) => Some(s),
            PointerFocus::Reprise => None,
        }
    }
}

impl From<WlSurface> for PointerFocus {
    fn from(s: WlSurface) -> Self {
        PointerFocus::Surface(s)
    }
}

impl PartialEq<WlSurface> for PointerFocus {
    fn eq(&self, other: &WlSurface) -> bool {
        self.surface() == Some(other)
    }
}

impl IsAlive for PointerFocus {
    fn alive(&self) -> bool {
        match self {
            PointerFocus::Surface(s) => s.alive(),
            PointerFocus::Reprise => true,
        }
    }
}

impl WaylandFocus for PointerFocus {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        self.surface().map(Cow::Borrowed)
    }
}

/// Forward a `PointerTarget` call to the client surface after any motion held for it
/// (`coalesce`); Reprise's own drawing hears nothing.
macro_rules! forward {
    ($($name:ident($($arg:ident: $ty:ty),*);)*) => {$(
        fn $name(&self, seat: &Seat<State>, data: &mut State, $($arg: $ty),*) {
            if let PointerFocus::Surface(s) = self {
                data.flush_motion();
                PointerTarget::<State>::$name(s, seat, data, $($arg),*);
            }
        }
    )*};
}

impl PointerTarget<State> for PointerFocus {
    /// Xwayland puts a press where its last motion was, and an enter alone leaves
    /// that at the screen's corner, so a motion to the same point follows the enter.
    fn enter(&self, seat: &Seat<State>, data: &mut State, event: &MotionEvent) {
        if let PointerFocus::Surface(s) = self {
            data.flush_motion();
            PointerTarget::<State>::enter(s, seat, data, event);
            if from_xwayland(s) {
                PointerTarget::<State>::motion(s, seat, data, event);
            }
        }
    }

    fn motion(&self, _: &Seat<State>, data: &mut State, event: &MotionEvent) {
        if let PointerFocus::Surface(s) = self {
            data.hold_motion(s, event);
        }
    }

    fn relative_motion(&self, _: &Seat<State>, data: &mut State, event: &RelativeMotionEvent) {
        if let PointerFocus::Surface(s) = self {
            data.hold_relative(s, event);
        }
    }

    fn frame(&self, seat: &Seat<State>, data: &mut State) {
        if let PointerFocus::Surface(s) = self
            && !data.pointers.motions.frame_held(s)
        {
            data.flush_motion();
            PointerTarget::<State>::frame(s, seat, data);
        }
    }

    forward! {
        button(event: &ButtonEvent);
        axis(frame: AxisFrame);
        gesture_swipe_begin(event: &GestureSwipeBeginEvent);
        gesture_swipe_update(event: &GestureSwipeUpdateEvent);
        gesture_swipe_end(event: &GestureSwipeEndEvent);
        gesture_pinch_begin(event: &GesturePinchBeginEvent);
        gesture_pinch_update(event: &GesturePinchUpdateEvent);
        gesture_pinch_end(event: &GesturePinchEndEvent);
        gesture_hold_begin(event: &GestureHoldBeginEvent);
        gesture_hold_end(event: &GestureHoldEndEvent);
        leave(serial: Serial, time: InputTime);
    }
}

macro_rules! forward_touch {
    ($($name:ident($($arg:ident: $ty:ty),*);)*) => {$(
        fn $name(&self, seat: &Seat<State>, data: &mut State, $($arg: $ty),*) {
            if let PointerFocus::Surface(s) = self {
                TouchTarget::<State>::$name(s, seat, data, $($arg),*);
            }
        }
    )*};
}

impl TouchTarget<State> for PointerFocus {
    forward_touch! {
        down(event: &DownEvent);
        up(event: &UpEvent);
        motion(event: &TouchMotion);
        frame(marker: FrameMarker);
        cancel(marker: FrameMarker);
        shape(event: &ShapeEvent);
        orientation(event: &OrientationEvent);
    }

    fn last_frame(&self, seat: &Seat<State>, data: &mut State) -> Option<FrameMarker> {
        TouchTarget::<State>::last_frame(self.surface()?, seat, data)
    }
}

fn from_xwayland(s: &WlSurface) -> bool {
    s.client().is_some_and(|c| c.get_data::<XWaylandClientData>().is_some())
}

pub enum Offer {
    /// A client's offer, and whether the drag was marked sandboxed as it was made.
    Wl {
        data: WlOfferData<DragSource>,
        marked: bool,
    },
    X11(X11Offer),
    Reprise(DragSource),
    /// Of a drag that Reprise refused. Its target hears of none.
    Refused,
}

/// An X11 target's offer, shared with the drag motion `coalesce` holds for it.
#[derive(Clone)]
pub struct X11Offer {
    window: Arc<X11Surface>,
    data: Arc<Mutex<XwmOfferData<DragSource>>>,
}

impl fmt::Debug for X11Offer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("X11Offer")
    }
}

impl X11Offer {
    fn lock(&self) -> MutexGuard<'_, XwmOfferData<DragSource>> {
        lock(&self.data)
    }

    /// Send `x` an `XdndPosition`, or keep `at` for when its `XdndStatus` comes.
    pub fn motion(
        &self,
        x: &X11Surface,
        data: &mut State,
        seat: &Seat<State>,
        at: Point<f64, Logical>,
        time: InputTime,
    ) {
        DndFocus::motion(x, data, Some(&mut *self.lock()), seat, at, time);
    }
}

impl OfferData for Offer {
    fn disable(&self) {
        match self {
            Offer::Wl { data, .. } => data.disable(),
            Offer::X11(o) => o.lock().disable(),
            Offer::Reprise(_) | Offer::Refused => {}
        }
    }

    fn drop(&self) {
        match self {
            Offer::Wl { data, .. } => data.drop(),
            Offer::X11(o) => OfferData::drop(&*o.lock()),
            Offer::Reprise(_) | Offer::Refused => {}
        }
    }

    fn validated(&self) -> bool {
        match self {
            Offer::Wl { data, .. } => data.validated(),
            Offer::X11(o) => o.lock().validated(),
            Offer::Reprise(s) => s.reprise_target(),
            Offer::Refused => false,
        }
    }
}

enum Target {
    X11(Box<X11Surface>),
    Wl(WlSurface),
    Reprise,
}

impl PointerFocus {
    fn target(&self, state: &State) -> Target {
        match self {
            PointerFocus::Surface(s) => match state.x11_window_of(s) {
                Some(x) => Target::X11(Box::new(x)),
                None => Target::Wl(s.clone()),
            },
            PointerFocus::Reprise => Target::Reprise,
        }
    }
}

impl DndFocus<State> for PointerFocus {
    type OfferData<S>
        = Offer
    where
        S: Source;

    fn enter<S: Source>(
        &self,
        data: &mut State,
        dh: &DisplayHandle,
        source: Arc<S>,
        seat: &Seat<State>,
        location: Point<f64, Logical>,
        serial: &Serial,
    ) -> Option<Offer> {
        data.flush_motion();
        data.dnd_actions_changed();
        let Some(source) = data.drag_source_for(source).map(Arc::new) else {
            return Some(Offer::Refused);
        };
        match self.target(data) {
            Target::X11(x) => DndFocus::enter(&*x, data, dh, source, seat, location, serial)
                .map(|o| Offer::X11(X11Offer { window: x.into(), data: Arc::new(Mutex::new(o)) })),
            Target::Wl(s) => {
                let marked = source.sandboxed();
                DndFocus::enter(&s, data, dh, source, seat, location, serial)
                    .map(|data| Offer::Wl { data, marked })
            }
            Target::Reprise => Some(Offer::Reprise((*source).clone())),
        }
    }

    fn motion<S: Source>(
        &self,
        data: &mut State,
        offer: Option<&mut Offer>,
        seat: &Seat<State>,
        location: Point<f64, Logical>,
        time: InputTime,
    ) {
        match (self.target(data), offer) {
            (Target::X11(_), Some(Offer::X11(o))) => {
                // An X11 target answers in a status the source never hears of;
                // what it last said stands for its accept.
                data.x11_target_answered(o.lock().validated());
                if let PointerFocus::Surface(s) = self {
                    data.hold_drag(s, location, time, Some(o.clone()));
                }
            }
            (Target::X11(x), None) => {
                data.flush_motion();
                DndFocus::<State>::motion::<S>(&*x, data, None, seat, location, time)
            }
            (Target::Wl(s), Some(offer @ Offer::Wl { .. })) if data.x11_mark_moved(offer) => {
                data.reoffer(&s, offer, seat, location);
            }
            (Target::Wl(s), Some(Offer::Wl { data: o, .. })) => {
                // The offer only passes on a change of the source's actions.
                if data.dnd_actions_changed() {
                    data.flush_motion();
                    DndFocus::motion(&s, data, Some(o), seat, location, time)
                } else {
                    data.hold_drag(&s, location, time, None)
                }
            }
            (Target::Wl(s), None) => data.hold_drag(&s, location, time, None),
            _ => {}
        }
    }

    fn leave<S: Source>(&self, data: &mut State, offer: Option<&mut Offer>, seat: &Seat<State>) {
        data.flush_motion();
        match (self.target(data), offer) {
            // The window may have closed under the drag, and its offer ends all the same.
            (_, Some(Offer::X11(o))) => {
                DndFocus::leave(&*o.window, data, Some(&mut *o.lock()), seat)
            }
            (Target::X11(x), None) => DndFocus::<State>::leave::<S>(&*x, data, None, seat),
            (Target::Wl(s), Some(Offer::Wl { data: o, .. })) => {
                DndFocus::leave(&s, data, Some(o), seat)
            }
            (Target::Wl(s), None) => DndFocus::<State>::leave::<S>(&s, data, None, seat),
            _ => {}
        }
    }

    fn drop<S: Source>(&self, data: &mut State, offer: Option<&mut Offer>, seat: &Seat<State>) {
        data.flush_motion();
        match (self.target(data), offer) {
            (Target::X11(x), Some(Offer::X11(o))) => {
                DndFocus::drop(&*x, data, Some(&mut *o.lock()), seat)
            }
            (Target::X11(x), None) => DndFocus::<State>::drop::<S>(&*x, data, None, seat),
            (Target::Wl(s), Some(Offer::Wl { data: o, .. })) => {
                DndFocus::drop(&s, data, Some(o), seat)
            }
            (Target::Wl(s), None) => DndFocus::<State>::drop::<S>(&s, data, None, seat),
            _ => {}
        }
    }
}

impl State {
    pub fn x11_window_of(&self, surface: &WlSurface) -> Option<X11Surface> {
        let w = self.window_for_surface(surface)?;
        self.win(w)?.x11().cloned()
    }

    /// Whether an X11 drag's mark changed since client offer `offer` was made.
    fn x11_mark_moved(&self, offer: &Offer) -> bool {
        matches!(offer, Offer::Wl { marked, .. } if self.drag_source().is_some_and(|d| d.sandboxed() != *marked))
    }

    /// Give `s`'s client a new offer for the drag in place of `offer`, whose types predate a
    /// change of its mark: a client's offer never changes its types. Runs at the next motion; a
    /// refused drag's files are never read through the old offer.
    fn reoffer(
        &mut self,
        s: &WlSurface,
        offer: &mut Offer,
        seat: &Seat<State>,
        at: Point<f64, Logical>,
    ) {
        let (Offer::Wl { data: old, .. }, Some(source)) = (&mut *offer, self.drag_source()) else {
            return;
        };
        self.flush_motion();
        DndFocus::leave(s, self, Some(old), seat);
        old.disable();
        let (dh, serial, marked) =
            (self.dh.clone(), SERIAL_COUNTER.next_serial(), source.sandboxed());
        if let Some(new) = DndFocus::enter(s, self, &dh, Arc::new(source), seat, at, &serial) {
            *offer = Offer::Wl { data: new, marked };
        }
    }

    /// The drag source a target is handed for the grab's `source`: the running
    /// drag's, or a new X11 one taken up here. None for any other.
    fn drag_source_for<S: Source>(&mut self, source: Arc<S>) -> Option<DragSource> {
        if let Some(s) = self.drag_source() {
            return Some(s);
        }
        // The press on a tray icon is Reprise's own, and nobody holds it.
        if self.seat_buttons.is_empty() && self.dnd.x11_finger.is_none() {
            return None;
        }
        let xwm = self.xwayland.wm_id()?;
        if !source.is_client_local(&xwm) {
            log::debug!("refusing a drag Reprise does not carry");
            return None;
        }
        let offered = source.metadata().map(|m| m.mime_types).unwrap_or_default();
        let (mark, census) = self.x11_drag_mark(&offered);
        let asker = self.xwayland.census().cloned();
        let drag = DragSource::x11(source, mark, asker.clone());
        if let (true, Some(asker)) = (census, asker) {
            asker.ask(Xdnd, Asked::Drag(drag.clone()));
        }
        Some(self.x11_drag_started(drag))
    }
}

#[cfg(test)]
mod tests {
    use crate::harness::{
        Harness, LEFT, TestClient, Toplevel,
        keys::KEY_ESC,
        x11::{X11Client, await_x, x_answer, x_once},
    };
    use crate::{input::BTN_RIGHT, window::WindowId};
    use x11rb::connection::Connection as _;
    use x11rb::protocol::{
        Event,
        xproto::{ConnectionExt as _, EventMask, GrabMode, GrabStatus},
    };

    /// The desk's touchscreen, once the server offers its programs touch.
    fn add_x11_touchscreen(h: &mut Harness, window: WindowId) {
        h.add_touchscreen();
        h.until("Xwayland takes touch", |s| {
            (s.win(window)).is_some_and(|w| s.accepts_touch(w.wl_surface()))
        });
    }

    /// A Wayland window that takes drags, and an X11 window apart from it.
    fn x11_beside_wayland() -> (Harness, X11Client, TestClient, Toplevel, WindowId) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let (mut c, target) = h.client("target.app", 300, 200);
        c.side.takes_drags = true;
        c.data_device();
        h.roundtrip(&mut c);
        let source = h.map_x11(&x, "source", 300, 200);
        h.state.move_to(target.id, 40, 40);
        h.state.move_to(source, 600, 400);
        (h, x, c, target, source)
    }

    #[test]
    fn an_x11_drag_starts_only_from_a_press_in_an_x11_window() {
        let (mut h, x, mut c, target, source) = x11_beside_wayland();
        let xid = h.x11_id(source);
        let (sx, sy) = h.centre(source);
        let (tx, ty) = h.centre(target.id);
        for (from, button, drags) in
            [(target.id, LEFT, false), (source, LEFT, true), (source, BTN_RIGHT, true)]
        {
            if drags {
                // Escape over an X11 window ends a drag that the program never hears of.
                h.pointer_to(sx, sy);
                h.button(LEFT, true);
                x.drag_text(xid);
                h.x11_handled(&x, source, "cancelled");
                h.pointer_to(sx + 20.0, sy);
                assert!(h.state.x11_drag_running());
                h.tap_key(KEY_ESC);
                assert!(!h.state.drag_running());
                h.button(LEFT, false);
            }
            let (px, py) = h.centre(from);
            h.pointer_to(px, py);
            h.button(button, true);
            x.drag_text(xid);
            h.x11_handled(&x, source, &format!("{button} {drags}"));
            h.pointer_to(px + 20.0, py);
            h.pointer_to(tx - 20.0, ty);
            assert_eq!(x_answer(&mut h, &x, &drags, drop_window_shown), drags, "one motion out");
            h.pointer_to(tx - 40.0, ty);
            let with = h.state.drag_button();
            assert_eq!(with, drags.then_some(button), "{button} pressed in {from:?}");
            h.roundtrip(&mut c);
            h.button(button, false);
            h.roundtrip(&mut c);
            let drops = std::mem::take(&mut c.side.drops);
            assert_eq!(drops, u32::from(drags), "{button} pressed in {from:?}");
        }

        // A program that freezes the X pointer keeps the press on its tray icon down.
        let _tray = crate::tray::headless(&mut h.state);
        let icon = crate::xwayland::tray::tests::dock(&mut h, &x, 20);
        let press = |h: &mut Harness| {
            x_once(h, &x, |c| {
                let (sync, free) = (GrabMode::SYNC, GrabMode::ASYNC);
                let grab =
                    c.grab_pointer(false, xid, EventMask::NO_EVENT, sync, free, 0u32, 0u32, 0u32);
                assert_eq!(grab.unwrap().reply().unwrap().status, GrabStatus::SUCCESS);
            });
            h.pointer_to(500.0, 760.0);
            h.state.x11_icon_clicked(icon, LEFT, (500, 760));
            h.until("the icon is pressed", |s| s.pointer().is_grabbed());
        };
        let thaw = |h: &mut Harness, text| {
            x_once(h, &x, |c| c.ungrab_pointer(0u32).unwrap().check().unwrap());
            crate::xwayland::tray::tests::retitle(h, &x, icon, text);
        };
        let later = |ms| crate::harness::clock::advance(std::time::Duration::from_millis(ms));
        press(&mut h);
        later(900);
        thaw(&mut h, "answered");
        h.until("the press ends with the answer", |s| !s.pointer().is_grabbed());
        press(&mut h);
        later(200);
        h.dispatch();
        assert!(h.state.pointer().is_grabbed(), "the limit of the press before");
        later(800);
        h.until("the press ends by itself", |s| !s.pointer().is_grabbed());
        thaw(&mut h, "after the limit");
        press(&mut h);
        c.side.drag_events = 0;
        x.drag_text(xid);
        h.x11_handled(&x, source, "from the icon");
        h.pointer_to(tx - 20.0, ty);
        h.pointer_to(tx, ty);
        h.roundtrip(&mut c);
        c.side.buttons.clear();
        h.button(LEFT, true);
        h.pointer_to(tx - 20.0, ty);
        thaw(&mut h, "after the late answer");
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [(LEFT, true)], "the person holds this press");
        h.button(LEFT, false);
        h.roundtrip(&mut c);
        assert_eq!((c.side.buttons.len(), c.side.drag_events), (2, 0), "no drag was held");
    }

    #[test]
    fn an_x11_drag_held_by_a_finger_drops_on_a_wayland_window() {
        let (mut h, x, mut c, target, source) = x11_beside_wayland();
        add_x11_touchscreen(&mut h, source);
        let xid = h.x11_id(source);
        let (sx, sy) = h.centre(source);
        let (tx, ty) = h.centre(target.id);
        h.finger_down(0, sx, sy);
        x.drag_text(xid);
        h.x11_handled(&x, source, "dragging");
        h.finger_to(0, sx + 20.0, sy);
        assert!(h.state.x11_drag_running());
        assert!(h.state.drag_finger().is_some());
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        let field = h.dialog_field();
        h.finger_to(0, field.0, field.1);
        assert!(h.state.drag_source().is_some_and(|d| d.reprise_target()), "the Run box takes it");
        h.finger_to(0, tx - 20.0, ty);
        h.finger_to(0, tx, ty);
        h.roundtrip(&mut c);
        let pointer = h.state.pointer();
        assert_eq!(h.state.pointer_location(), (tx, ty).into());
        h.button(LEFT, true);
        h.button(LEFT, false);
        assert!(pointer.is_grabbed(), "a mouse click lets go of nothing");
        let held = pointer.grab_start_data().expect("the held button");
        let on = held.focus.and_then(|(f, _)| h.state.x11_window_of(f.surface()?));
        assert_eq!(
            (held.button, on.map(|x| x.window_id())),
            (LEFT, Some(xid)),
            "the dragging program sees the pointer drag"
        );
        h.finger_up(0);
        assert!(!pointer.is_grabbed(), "the button is up");
        h.roundtrip(&mut c);
        assert!(!h.state.drag_running());
        assert_eq!(c.side.drops, 1);
    }

    #[test]
    fn a_cancelled_finger_takes_its_x11_drag_off_every_x11_window_before_the_button_comes_up() {
        use x11rb::protocol::xproto::{ChangeWindowAttributesAux, EventMask};

        for locks in [false, true] {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            let x = h.connect_x11();
            let source = h.map_x11(&x, "source", 300, 200);
            let other = h.map_x11(&x, "other", 300, 200);
            add_x11_touchscreen(&mut h, source);
            h.state.move_to(source, 600, 400);
            h.state.move_to(other, 40, 40);
            let xid = h.x11_id(source);
            let (sx, sy) = h.centre(source);
            let (tx, ty) = h.centre(other);
            x_once(&mut h, &x, |c| {
                let buttons = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE;
                let hears = ChangeWindowAttributesAux::new().event_mask(buttons);
                (c.change_window_attributes(xid, &hears).expect("the mask"))
                    .check()
                    .expect("the window's events");
            });
            h.finger_down(0, sx, sy);
            x.drag_text(xid);
            h.x11_handled(&x, source, "dragging");
            h.finger_to(0, sx + 20.0, sy);
            h.finger_to(0, tx, ty);
            assert!(h.state.x11_drag_running(), "the drag is on");
            if locks {
                crate::lockview::lock(&mut h.state);
            } else {
                h.finger_cancel(0);
            }
            assert!(!h.state.drag_running(), "the drag ended");
            let (rx, ry) = x_once(&mut h, &x, |c| {
                await_x(c, |e| match e {
                    Event::ButtonRelease(e) => Some((e.root_x, e.root_y)),
                    _ => None,
                })
            });
            for id in [source, other] {
                let f = h.state.win(id).expect("the window").frame_rect();
                assert!(!f.contains(rx.into(), ry.into()), "{rx},{ry} is on {f:?}");
            }
            assert_eq!(h.state.pointer_location(), (tx, ty).into());
        }
    }

    fn takes_x11_drags(h: &mut Harness, x: &X11Client, xid: u32) {
        use x11rb::protocol::xproto::{AtomEnum, PropMode};
        use x11rb::wrapper::ConnectionExt as _;
        x_once(h, x, |c| {
            let aware = x.atom("XdndAware");
            c.change_property32(PropMode::REPLACE, xid, aware, AtomEnum::ATOM, &[5])
                .expect("XdndAware")
                .check()
                .expect("the property");
        });
    }

    /// Accepts each `XdndPosition` X window `xid` hears until `until` comes, and returns the
    /// names of the messages it heard.
    fn accept_x11_drag(h: &mut Harness, x: &X11Client, xid: u32, until: &[&str]) -> Vec<String> {
        use x11rb::protocol::xproto::{ClientMessageEvent, EventMask};
        x_once(h, x, |c| {
            let (status, copy) = (x.atom("XdndStatus"), x.atom("XdndActionCopy"));
            let mut heard = Vec::new();
            loop {
                let (kind, from) = await_x(c, |e| match e {
                    Event::ClientMessage(m) => Some((m.type_, m.data.as_data32()[0])),
                    _ => None,
                });
                let name = c.get_atom_name(kind).unwrap().reply().unwrap().name;
                let name = String::from_utf8(name).expect("an atom's name");
                if name == "XdndPosition" {
                    let answer = ClientMessageEvent::new(32, from, status, [xid, 1, 0, 0, copy]);
                    c.send_event(false, from, EventMask::NO_EVENT, answer).expect("the message");
                    c.flush().expect("X flush");
                }
                let last = until.contains(&name.as_str());
                heard.push(name);
                if last {
                    return heard;
                }
            }
        })
    }

    #[test]
    fn an_x11_target_that_answers_twice_hears_the_place_and_action_of_the_drag_and_one_drop() {
        use wayland_client::protocol::wl_data_device_manager::DndAction;
        use x11rb::protocol::xproto::{ClientMessageEvent, EventMask};
        let (mut h, x, mut c, source, target) = x11_beside_wayland();
        let xid = h.x11_id(target);
        takes_x11_drags(&mut h, &x, xid);
        let (sx, sy) = h.centre(source.id);
        h.pointer_to(sx, sy);
        h.button(LEFT, true);
        h.roundtrip(&mut c);
        let data = c.data_source(&["text/plain"], b"x");
        data.set_actions(DndAction::Copy | DndAction::Move);
        let (origin, serial) = (c.side.shells[source.shell].surface.clone(), c.side.button_serial);
        c.data_device().start_drag(Some(&data), &origin, None, serial);
        h.roundtrip(&mut c);

        let names = ["XdndStatus", "XdndPosition", "XdndDrop", "XdndActionMove", "XdndActionCopy"];
        let [status, position, dropped, mv, copy] = names.map(|n| x.atom(n));
        let mut turn = 0;
        // The last place and action heard, and the drops. As Java crossing into a component: a
        // move of its own choice first, then what it is asked.
        let mut heard = |h: &mut Harness, crossing: bool| {
            h.state.flush_motion();
            let (mut own, mut last, mut drops) = (crossing.then_some(mv), None, 0);
            for _ in 0..8 {
                let events = x_once(h, &x, |c| {
                    c.get_input_focus().unwrap().reply().unwrap();
                    std::iter::from_fn(|| c.poll_for_event().unwrap()).collect::<Vec<_>>()
                });
                for e in events {
                    let Event::ClientMessage(m) = e else { continue };
                    let [from, _, at, _, asked] = m.data.as_data32();
                    drops += u32::from(m.type_ == dropped);
                    if m.type_ == position {
                        last = Some((at >> 16, at & 0xffff, asked));
                        for action in own.take().into_iter().chain([asked]) {
                            let say = [xid, 1, 0, 0, action];
                            let answer = ClientMessageEvent::new(32, from, status, say);
                            x.conn().send_event(false, from, EventMask::NO_EVENT, answer).unwrap();
                        }
                    }
                }
                turn += 1;
                h.x11_handled(&x, target, &format!("turn {turn}"));
            }
            (last, drops)
        };
        let (tx, ty) = h.centre(target);
        let place = |x: f64| Some((x as u32, ty as u32, copy));
        h.pointer_to(tx - 100.0, ty);
        assert_eq!(heard(&mut h, false), (place(tx - 100.0), 0));
        h.pointer_to(tx, ty);
        assert_eq!(heard(&mut h, true), (place(tx), 0));
        h.pointer_to(tx + 100.0, ty);
        h.button(LEFT, false);
        assert_eq!(heard(&mut h, true), (place(tx + 100.0), 1));
    }

    #[test]
    fn a_wayland_drag_held_by_a_finger_drops_on_an_x11_window() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let target = h.map_x11(&x, "target", 300, 200);
        let xid = h.x11_id(target);
        takes_x11_drags(&mut h, &x, xid);
        h.add_touchscreen();
        let mut c = h.connect_as(i32::MAX - 966);
        let source = h.map_toplevel(&mut c, "source.app", 300, 200);
        c.bind_touch();
        h.roundtrip(&mut c);
        h.state.move_to(source.id, 40, 40);
        h.state.move_to(target, 600, 400);
        let (sx, sy) = h.centre(source.id);
        let (tx, ty) = h.centre(target);
        h.finger_down(0, sx, sy);
        h.roundtrip(&mut c);
        c.start_touch_text_drag(source.shell);
        h.roundtrip(&mut c);
        h.finger_to(0, tx - 20.0, ty);
        let entered = accept_x11_drag(&mut h, &x, xid, &["XdndPosition"]);
        assert!(entered.iter().any(|m| m == "XdndEnter"), "{entered:?}");
        h.x11_handled(&x, target, "accepted");
        h.finger_to(0, tx, ty);
        h.finger_up(0);
        let ended = accept_x11_drag(&mut h, &x, xid, &["XdndDrop", "XdndLeave"]);
        assert_eq!(ended.last().map(String::as_str), Some("XdndDrop"), "{ended:?}");
        assert!(!h.state.drag_running());
        let taken = h.state.drop_handover.clone();
        for (front, what) in [(target, "an open window that it asks to raise"), (source.id, "once")]
        {
            h.state.focus_window(source.id);
            crate::focus::tests::ask_active(&mut h, &x, xid);
            assert_eq!(h.state.focused, Some(front), "{what}");
        }
        h.state.drop_handover = taken;
        let asks = h.map_x11(&x, "asks", 100, 60);
        assert_eq!(h.state.focused, Some(asks), "the box it answers the drop with");
        h.state.focus_window(source.id);
        h.map_x11(&x, "asks", 100, 60);
        assert_eq!(h.state.focused, Some(source.id), "one window for one drop");
    }

    /// Answers the next reads of `XdndSelection`, one of each type in `types`, the last asked
    /// first and each with its type's name. Returns the times they were asked with.
    fn answer_x11_reads<const N: usize>(
        h: &mut Harness,
        x: &X11Client,
        types: [&str; N],
    ) -> [u32; N] {
        use x11rb::protocol::xproto::{
            EventMask, PropMode, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
        };
        use x11rb::wrapper::ConnectionExt as _;
        x_once(h, x, |c| {
            let mut asked = types.map(|_| {
                await_x(c, |e| match e {
                    Event::SelectionRequest(r) => Some(*r),
                    _ => None,
                })
            });
            let times = asked.map(|r| r.time);
            asked.reverse();
            for r in asked {
                let name = types.into_iter().find(|t| x.atom(t) == r.target).expect("a type");
                c.change_property8(
                    PropMode::REPLACE,
                    r.requestor,
                    r.property,
                    r.target,
                    name.as_bytes(),
                )
                .expect("the answer");
                let answer = SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: r.time,
                    requestor: r.requestor,
                    selection: r.selection,
                    target: r.target,
                    property: r.property,
                };
                c.send_event(false, r.requestor, EventMask::NO_EVENT, answer).expect("the notice");
            }
            c.flush().expect("X flush");
            times
        })
    }

    /// Whether the window that takes X11 programs' drags for Wayland ones covers the screen.
    fn drop_window_shown(c: &x11rb::rust_connection::RustConnection) -> bool {
        use x11rb::protocol::xproto::{AtomEnum, MapState};
        let root = c.setup().roots[0].root;
        let children = c.query_tree(root).unwrap().reply().expect("the windows").children;
        children.into_iter().any(|w| {
            let name = c.get_property(false, w, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 64);
            let named = (name.unwrap().reply()).is_ok_and(|n| n.value == b"Smithay XDND proxy");
            named
                && (c.get_window_attributes(w).unwrap().reply())
                    .is_ok_and(|a| a.map_state == MapState::VIEWABLE)
        })
    }

    #[test]
    fn each_read_of_an_x11_drag_gets_its_own_data() {
        const TYPES: [&str; 2] = ["TEXT", "text/html"];
        const MOVED: u32 = 5;
        const DROPPED: u32 = 9;
        let (mut h, x, mut c, target, source) = x11_beside_wayland();
        let xid = h.x11_id(source);
        let (sx, sy) = h.centre(source);
        let (tx, ty) = h.centre(target.id);
        for (asked, time) in [
            ("before the first position", MOVED),
            ("over the window", MOVED),
            ("after the drop", DROPPED),
        ] {
            let read_both = |h: &mut Harness, c: &mut TestClient, says: &dyn Fn()| {
                let reads = [c.ask_drag("text/plain"), c.ask_drag("text/html")];
                h.roundtrip(c);
                says();
                assert_eq!(answer_x11_reads(h, &x, TYPES), [time; 2], "{asked}");
                let got = reads.map(|r| String::from_utf8(h.read_asked(r)).expect("text"));
                assert_eq!(got, TYPES, "{asked}");
            };
            h.pointer_to(sx, sy);
            h.button(LEFT, true);
            x.enter_drag(xid, TYPES);
            if asked != "before the first position" {
                x.move_drag(xid, MOVED);
            }
            h.x11_handled(&x, source, asked);
            h.pointer_to(tx - 20.0, ty);
            h.pointer_to(tx, ty);
            h.roundtrip(&mut c);
            if asked != "after the drop" {
                read_both(&mut h, &mut c, &|| x.move_drag(xid, MOVED));
            }
            h.button(LEFT, false);
            h.roundtrip(&mut c);
            if asked == "after the drop" {
                read_both(&mut h, &mut c, &|| x.drop_drag(xid, DROPPED));
            } else {
                x.drop_drag(xid, DROPPED);
            }
            // The target never says that it finished.
            assert!(!x_answer(&mut h, &x, &false, drop_window_shown), "{asked}");
        }
        assert_eq!(c.side.drops, 2, "each drop but the one from before the source's actions");
    }

    /// Drags text from X11 `window` over `at` and lets go there when `drops` is set.
    fn drag_x11_text(
        h: &mut Harness,
        x: &X11Client,
        c: &mut TestClient,
        window: WindowId,
        at: (f64, f64),
        drops: bool,
    ) {
        let xid = h.x11_id(window);
        let (px, py) = h.centre(window);
        h.pointer_to(px, py);
        h.button(LEFT, true);
        x.drag_text(xid);
        let mark = format!("{}+", h.state.win(window).expect("the window").title());
        h.x11_handled(x, window, &mark);
        h.pointer_to(at.0 - 20.0, at.1);
        h.pointer_to(at.0, at.1);
        h.roundtrip(c);
        if drops {
            h.button(LEFT, false);
            x.drop_drag(xid, x11rb::CURRENT_TIME);
            h.roundtrip(c);
        }
    }

    #[test]
    fn an_x11_drop_that_takes_long_outlives_the_next_x11_drag() {
        let (mut h, x, mut c, target, source) = x11_beside_wayland();
        let other = h.map_x11(&x, "other", 300, 200);
        h.state.move_to(other, 600, 40);
        let over = h.centre(target.id);
        drag_x11_text(&mut h, &x, &mut c, source, over, false);
        h.button(LEFT, false);
        h.roundtrip(&mut c);
        let hung = c.ask_drag("text/plain");
        h.roundtrip(&mut c);
        drag_x11_text(&mut h, &x, &mut c, source, over, true);
        assert_eq!(h.read_asked(hung), b"", "the program never said that it dropped");
        let unpacked = c.ask_drag("text/plain");
        h.roundtrip(&mut c);

        let xid = h.x11_id(other);
        drag_x11_text(&mut h, &x, &mut c, other, over, false);
        let silent = c.ask_drag("text/plain");
        assert_eq!(h.read_asked(silent), b"", "a read over the window ends after 10 s");
        h.tap_key(KEY_ESC);
        h.button(LEFT, false);
        x.drop_drag(xid, x11rb::CURRENT_TIME);

        drag_x11_text(&mut h, &x, &mut c, other, over, true);
        assert_eq!(c.side.drops, 3);
        let orphan = c.ask_drag("text/plain");
        h.roundtrip(&mut c);
        x.conn().destroy_window(xid).expect("destroy_window");
        x.conn().flush().expect("X flush");
        assert_eq!(h.read_asked(orphan), b"", "a read ends with the program it was asked of");

        answer_x11_reads(&mut h, &x, ["TEXT"]);
        assert_eq!(h.read_asked(unpacked), b"TEXT", "the first drop's file came late");
    }

    #[test]
    fn a_kept_offer_of_an_x11_drop_reads_no_later_drag() {
        let (mut h, x, mut c, target, source) = x11_beside_wayland();
        let (mut writer, from) = h.client("writer.app", 300, 200);
        h.state.move_to(from.id, 40, 400);
        let xid = h.x11_id(source);
        takes_x11_drags(&mut h, &x, xid);
        let over = h.centre(target.id);
        drag_x11_text(&mut h, &x, &mut c, source, over, true);
        let read = c.ask_drag("text/plain");
        h.roundtrip(&mut c);
        answer_x11_reads(&mut h, &x, ["TEXT"]);
        assert_eq!(h.read_asked(read), b"TEXT", "until then it reads its own");

        let ((fx, fy), (sx, sy)) = (h.centre(from.id), h.centre(source));
        h.pointer_to(fx, fy);
        h.button(LEFT, true);
        h.roundtrip(&mut writer);
        writer.start_text_drag(from.shell);
        h.roundtrip(&mut writer);
        h.pointer_to(sx, sy);
        let read = c.ask_drag("text/plain");
        assert_eq!(h.read_asked(read), b"", "a Wayland program's drag over an X11 window");
        h.button(LEFT, false);
        h.roundtrip(&mut writer);

        drag_x11_text(&mut h, &x, &mut c, source, (sx, sy), false);
        let read = c.ask_drag("text/plain");
        assert_eq!(h.read_asked(read), b"", "the same X11 program's next drag");
    }

    #[test]
    fn a_drag_onto_an_x11_window_that_is_gone_or_hangs_lets_x11_programs_drag_again() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let (mut c, source) = h.client("source.app", 300, 200);
        c.data_device();
        h.roundtrip(&mut c);
        let next = h.map_x11(&x, "next", 300, 200);
        h.state.move_to(source.id, 40, 40);
        h.state.move_to(next, 600, 40);
        let next_xid = h.x11_id(next);
        for (then, dropped) in
            [("hidden", false), ("closed", false), ("closed", true), ("hung", true)]
        {
            let row = format!("{then}, dropped {dropped}");
            let target = h.map_x11(&x, "target", 300, 200);
            h.state.move_to(target, 600, 400);
            let xid = h.x11_id(target);
            takes_x11_drags(&mut h, &x, xid);
            let (sx, sy) = h.centre(source.id);
            let (tx, ty) = h.centre(target);
            h.pointer_to(sx, sy);
            h.button(LEFT, true);
            h.roundtrip(&mut c);
            c.side.source_ends.clear();
            c.side.source_drops = 0;
            c.start_text_drag(source.shell);
            h.roundtrip(&mut c);
            h.pointer_to(tx, ty);
            accept_x11_drag(&mut h, &x, xid, &["XdndPosition"]);
            h.x11_handled(&x, target, "accepted");
            if dropped {
                h.button(LEFT, false);
                accept_x11_drag(&mut h, &x, xid, &["XdndDrop"]);
            }
            match then {
                "hidden" => _ = h.hide_x11(&x, target),
                "closed" => {
                    x.conn().destroy_window(xid).expect("destroy_window");
                    // The window goes from the list as it unmaps; the drag ends as it is destroyed.
                    h.x11_handled(&x, next, "closed");
                }
                _ => {}
            }
            h.roundtrip(&mut c);
            assert_eq!(h.state.drag_running(), !dropped, "{row}: a running drag goes on");
            assert_eq!(c.side.source_drops, usize::from(dropped), "{row}: drops heard");
            assert_eq!(c.side.source_ends, vec![false; usize::from(then == "closed" && dropped)]);
            if !dropped {
                h.pointer_to(sx, sy);
                h.button(LEFT, false);
            }
            let (nx, ny) = h.centre(next);
            h.pointer_to(nx, ny);
            h.button(LEFT, true);
            x.drag_text(next_xid);
            h.x11_handled(&x, next, &row);
            let selection = x.atom("XdndSelection");
            let owner = x_once(&mut h, &x, |c| {
                c.get_selection_owner(selection).unwrap().reply().expect("the owner").owner
            });
            assert_eq!(owner, next_xid, "{row}");
            h.button(LEFT, false);
            h.roundtrip(&mut c);
            assert_eq!(c.side.source_ends, [false], "{row}: the first drag ended once");
            if then == "hung" {
                h.hide_x11(&x, target);
            }
        }
    }
}
