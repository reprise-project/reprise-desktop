//! The pointer devices and protocols: `[mouse]` and `[touchpad]` are pushed to libinput (a pointer
//! that can tap is a touchpad). Gestures go to the surface with pointer focus; a swipe with
//! `[gestures] fingers` is the compositor's own.

use smithay::{
    backend::input::{
        AxisSource, Event, GestureBeginEvent, GestureEndEvent, GesturePinchUpdateEvent,
        GestureSwipeUpdateEvent, InputBackend, InputEvent,
    },
    input::pointer::{
        GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent, GesturePinchEndEvent,
        GesturePinchUpdateEvent as PinchUpdate, GestureSwipeBeginEvent, GestureSwipeEndEvent,
        GestureSwipeUpdateEvent as SwipeUpdate,
    },
    reexports::{
        calloop::RegistrationToken,
        input::{
            AccelProfile, ClickMethod, Device, DeviceCapability, ScrollMethod, SendEventsMode,
            TapButtonMap,
        },
        wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::{
        cursor_shape::CursorShapeManagerState, pointer_constraints::PointerConstraintsState,
        pointer_gestures::PointerGesturesState, pointer_warp::PointerWarpManager,
        relative_pointer::RelativePointerManagerState,
    },
};

use crate::{
    compositor::State,
    config::{self, Config, PointerConfig},
    inputproto::AppSession,
    promptnotice::At,
    raster::Rect,
};

/// The window or box under the pointer and its frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Under {
    pub what: At,
    pub frame: Rect,
}

pub struct Pointers {
    devices: Vec<Device>,
    pub focus: Option<(WlSurface, Point<f64, Logical>)>,
    pub constrained: Option<WlSurface>,
    /// `constrained`'s origin when the pointer was last over it, for a lock's hint once the
    /// pointer has left it; with a window, as an offset from the window's surface origin.
    pub constrained_origin: (Option<crate::window::WindowId>, Point<f64, Logical>),
    /// Where a lock Smithay released on a pointer leave puts the pointer.
    pub released_at: Option<Point<f64, Logical>>,
    pub hovered_at: Option<std::time::Instant>,
    /// `Scene::changes` as of the last look under the pointer; None makes the next turn look.
    pub looked_at: Option<u64>,
    /// That look found the pointer held or hidden, so nothing heard of it yet.
    pub unheard: bool,
    pub under: Option<Under>,
    /// What came or moved under the pointer while it rested, and when.
    pub slid: Option<(At, std::time::Instant)>,
    /// What the person moved or sized last, as it lay when they let it go, and when.
    pub let_go: Option<(Under, std::time::Instant)>,
    /// Per program that moved the pointer the last time it did (`State::note_led`).
    pub led: Vec<(Option<AppSession>, std::time::Instant)>,
    pub owed: Option<smithay::backend::input::InputTime>,
    pub settle_timer: Option<RegistrationToken>,
    pub swipe: Option<KeptSwipe>,
    /// The gesture a client heard begin and not end.
    pub client_gesture: Option<Gesture>,
    /// Client motion held for the next delivery (`coalesce`) and its timer.
    pub motions: crate::coalesce::Motions<WlSurface>,
    pub motion_timer: Option<RegistrationToken>,
    /// The drag source's actions a target last heard of (`dnd_actions_changed`).
    pub drag_actions: Vec<smithay::input::dnd::DndAction>,
    pub absolute: crate::constraint::AbsoluteTrail,
    pub v120: V120Carry,
    _globals: Globals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Swipe,
    Pinch,
    Hold,
}

struct Globals {
    _constraints: PointerConstraintsState,
    _relative: RelativePointerManagerState,
    _gestures: PointerGesturesState,
    _cursor_shape: CursorShapeManagerState,
    _warp: PointerWarpManager,
}

impl Pointers {
    pub fn new(dh: &DisplayHandle) -> Pointers {
        Pointers {
            devices: Vec::new(),
            focus: None,
            constrained: None,
            constrained_origin: (None, Point::default()),
            released_at: None,
            hovered_at: None,
            looked_at: None,
            unheard: false,
            under: None,
            slid: None,
            let_go: None,
            led: Vec::new(),
            owed: None,
            settle_timer: None,
            swipe: None,
            client_gesture: None,
            motions: Default::default(),
            motion_timer: None,
            drag_actions: Vec::new(),
            absolute: Default::default(),
            v120: Default::default(),
            _globals: Globals {
                _constraints: PointerConstraintsState::new::<State>(dh),
                _relative: RelativePointerManagerState::new::<State>(dh),
                _gestures: PointerGesturesState::new::<State>(dh),
                _cursor_shape: CursorShapeManagerState::new::<State>(dh),
                _warp: PointerWarpManager::new::<State>(dh),
            },
        }
    }

    pub fn added(&mut self, device: &mut Device, cfg: &Config) {
        if !device.has_capability(DeviceCapability::Pointer) {
            return;
        }
        apply(cfg, device);
        self.devices.push(device.clone());
    }

    pub fn removed(&mut self, device: &Device) {
        self.devices.retain(|d| d != device);
    }

    pub fn apply_all(&mut self, cfg: &Config) {
        for d in &mut self.devices {
            apply(cfg, d);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caps {
    pub tap_fingers: u32,
    pub accel: bool,
    pub accel_profiles: Vec<AccelProfile>,
    pub scroll_methods: Vec<ScrollMethod>,
    pub natural: bool,
    pub dwt: bool,
    pub middle: bool,
    pub left_handed: bool,
    pub send_events: SendEventsMode,
    pub click_methods: Vec<ClickMethod>,
    pub click_default: Option<ClickMethod>,
}

impl Caps {
    pub fn is_touchpad(&self) -> bool {
        self.tap_fingers > 0
    }

    fn of(d: &Device) -> Caps {
        Caps {
            tap_fingers: d.config_tap_finger_count(),
            accel: d.config_accel_is_available(),
            accel_profiles: d.config_accel_profiles(),
            scroll_methods: d.config_scroll_methods(),
            natural: d.config_scroll_has_natural_scroll(),
            dwt: d.config_dwt_is_available(),
            middle: d.config_middle_emulation_is_available(),
            left_handed: d.config_left_handed_is_available(),
            send_events: d.config_send_events_modes(),
            click_methods: d.config_click_methods(),
            click_default: d.config_click_default_method(),
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub speed: Option<f64>,
    pub profile: Option<AccelProfile>,
    pub natural: Option<bool>,
    pub tap: Option<bool>,
    pub tap_map: Option<TapButtonMap>,
    pub scroll: Option<ScrollMethod>,
    pub dwt: Option<bool>,
    pub middle: Option<bool>,
    pub left_handed: Option<bool>,
    pub send_events: Option<SendEventsMode>,
    pub click: Option<ClickMethod>,
}

pub fn plan(cfg: &Config, caps: &Caps) -> Plan {
    let pointer: &PointerConfig = if caps.is_touchpad() {
        &cfg.touchpad.pointer
    } else {
        &cfg.mouse
    };
    let mut plan = Plan::default();
    if caps.accel {
        plan.speed = Some(pointer.speed);
        let want = if pointer.acceleration {
            AccelProfile::Adaptive
        } else {
            AccelProfile::Flat
        };
        if caps.accel_profiles.contains(&want) {
            plan.profile = Some(want);
        }
    }
    if caps.natural {
        plan.natural = Some(pointer.natural_scroll);
    }
    if caps.middle {
        plan.middle = Some(pointer.middle_emulation);
    }
    if caps.left_handed {
        plan.left_handed = Some(pointer.left_handed);
    }
    if caps.is_touchpad() {
        let tp = &cfg.touchpad;
        let want = if !tp.enabled {
            SendEventsMode::DISABLED
        } else if tp.disable_with_mouse {
            SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE
        } else {
            SendEventsMode::ENABLED
        };
        // ENABLED is no bit, so every device takes it.
        plan.send_events = if caps.send_events.contains(want) {
            Some(want)
        } else {
            tp.enabled.then_some(SendEventsMode::ENABLED)
        };
        let click = match tp.click_method {
            config::ClickMethod::Default => caps.click_default,
            config::ClickMethod::Areas => Some(ClickMethod::ButtonAreas),
            config::ClickMethod::Clickfinger => Some(ClickMethod::Clickfinger),
        };
        plan.click = click.filter(|m| caps.click_methods.contains(m));
        plan.tap = Some(tp.tap_to_click);
        if caps.tap_fingers >= 2 {
            plan.tap_map = Some(if tp.two_finger_tap_right_click {
                TapButtonMap::LeftRightMiddle
            } else {
                TapButtonMap::LeftMiddleRight
            });
        }
        let want = if tp.two_finger_scroll {
            ScrollMethod::TwoFinger
        } else {
            ScrollMethod::Edge
        };
        if caps.scroll_methods.contains(&want) {
            plan.scroll = Some(want);
        }
        if caps.dwt {
            plan.dwt = Some(tp.disable_while_typing);
        }
    }
    plan
}

fn apply(cfg: &Config, d: &mut Device) {
    let caps = Caps::of(d);
    let plan = plan(cfg, &caps);
    if let Some(v) = plan.speed {
        let _ = d.config_accel_set_speed(v);
    }
    if let Some(v) = plan.profile {
        let _ = d.config_accel_set_profile(v);
    }
    if let Some(v) = plan.natural {
        let _ = d.config_scroll_set_natural_scroll_enabled(v);
    }
    if let Some(v) = plan.tap {
        let _ = d.config_tap_set_enabled(v);
    }
    if let Some(v) = plan.tap_map {
        let _ = d.config_tap_set_button_map(v);
    }
    if let Some(v) = plan.scroll {
        let _ = d.config_scroll_set_method(v);
    }
    if let Some(v) = plan.dwt {
        let _ = d.config_dwt_set_enabled(v);
    }
    if let Some(v) = plan.middle {
        let _ = d.config_middle_emulation_set_enabled(v);
    }
    if let Some(v) = plan.left_handed {
        let _ = d.config_left_handed_set(v);
    }
    if let Some(v) = plan.click {
        let _ = d.config_click_set_method(v);
    }
    if let Some(v) = plan.send_events {
        let _ = d.config_send_events_set_mode(v);
    }
    log::info!(
        "{} {}: {plan:?}",
        if caps.is_touchpad() {
            "touchpad"
        } else {
            "mouse"
        },
        d.name()
    );
}

/// A finger's scroll takes the touchpad's `scroll_speed`, a wheel's or a button scroll the mouse's.
pub fn scroll_speed(cfg: &Config, source: AxisSource) -> f64 {
    match source {
        AxisSource::Finger => cfg.touchpad.pointer.scroll_speed,
        _ => cfg.mouse.scroll_speed,
    }
}

/// The 120ths of a notch scaled by `scroll_speed` and not yet sent, per axis (horizontal,
/// vertical), so a speed that splits a notch sums to the right count over the events.
#[derive(Debug, Default)]
pub struct V120Carry {
    source: Option<AxisSource>,
    rest: [f64; 2],
}

impl V120Carry {
    /// The whole 120ths to send for `v120` (already scaled) on `axis` (0 horizontal, 1
    /// vertical), without storing the rest: [`Self::commit`] does once the frame is sent.
    pub fn peek(&self, source: AxisSource, axis: usize, v120: f64) -> i32 {
        (self.rest_for(source)[axis] + v120).round() as i32
    }

    /// Stores what rounding leaves of each axis's `v120` (already scaled), as sent from
    /// [`Self::peek`]; a change of source starts afresh.
    pub fn commit(&mut self, source: AxisSource, v120: [Option<f64>; 2]) {
        let mut rest = self.rest_for(source);
        for (rest, v120) in rest.iter_mut().zip(v120) {
            if let Some(v120) = v120 {
                let total = *rest + v120;
                *rest = total - total.round();
            }
        }
        *self = V120Carry {
            source: Some(source),
            rest,
        };
    }

    fn rest_for(&self, source: AxisSource) -> [f64; 2] {
        if self.source == Some(source) {
            self.rest
        } else {
            [0.0; 2]
        }
    }
}

impl State {
    /// `None` flips it. Live at once, in config.toml when it changed, and in the on-screen panel.
    pub fn set_touchpad(&mut self, on: Option<bool>) {
        let was = self.config.touchpad.enabled;
        let on = on.unwrap_or(!was);
        if on != was {
            self.config.touchpad.enabled = on;
            self.pointers.apply_all(&self.config);
            let key = repriseconf::key("touchpad", "enabled");
            crate::configwrite::save_flag(&self.config_path, key, on);
        }
        self.show_osd(&crate::media::Report::Touchpad { on });
    }

    pub fn gesture<B: InputBackend>(&mut self, event: InputEvent<B>) {
        // The login screen takes none, and the overview and desktops behind it must not.
        if self.host == crate::compositor::Host::Greeter {
            return;
        }
        if self.keep_swipe(&event) {
            return;
        }
        if self.inputproto.gated()
            || self.console_holds_input()
            || self.switcher.is_open()
            || self.panels.takes_pointer()
        {
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let (kind, begins, ends) = match &event {
            InputEvent::GestureSwipeBegin { .. } => (Gesture::Swipe, true, false),
            InputEvent::GestureSwipeUpdate { .. } => (Gesture::Swipe, false, false),
            InputEvent::GestureSwipeEnd { .. } => (Gesture::Swipe, false, true),
            InputEvent::GesturePinchBegin { .. } => (Gesture::Pinch, true, false),
            InputEvent::GesturePinchUpdate { .. } => (Gesture::Pinch, false, false),
            InputEvent::GesturePinchEnd { .. } => (Gesture::Pinch, false, true),
            InputEvent::GestureHoldBegin { .. } => (Gesture::Hold, true, false),
            InputEvent::GestureHoldEnd { .. } => (Gesture::Hold, false, true),
            _ => return,
        };
        // The rest of a gesture whose begin the client never heard, or that ended cancelled.
        if !begins && self.pointers.client_gesture != Some(kind) {
            return;
        }
        if begins {
            self.cancel_client_gesture();
            self.pointers.client_gesture = Some(kind);
        } else if ends {
            self.pointers.client_gesture = None;
        }
        let serial = SERIAL_COUNTER.next_serial();
        match event {
            InputEvent::GestureSwipeBegin { event } => pointer.gesture_swipe_begin(
                self,
                &GestureSwipeBeginEvent {
                    serial,
                    time: Event::time(&event),
                    fingers: event.fingers(),
                },
            ),
            InputEvent::GestureSwipeUpdate { event } => pointer.gesture_swipe_update(
                self,
                &SwipeUpdate {
                    time: Event::time(&event),
                    delta: GestureSwipeUpdateEvent::delta(&event),
                },
            ),
            InputEvent::GestureSwipeEnd { event } => pointer.gesture_swipe_end(
                self,
                &GestureSwipeEndEvent {
                    serial,
                    time: Event::time(&event),
                    cancelled: event.cancelled(),
                },
            ),
            InputEvent::GesturePinchBegin { event } => pointer.gesture_pinch_begin(
                self,
                &GesturePinchBeginEvent {
                    serial,
                    time: Event::time(&event),
                    fingers: event.fingers(),
                },
            ),
            InputEvent::GesturePinchUpdate { event } => pointer.gesture_pinch_update(
                self,
                &PinchUpdate {
                    time: Event::time(&event),
                    delta: GesturePinchUpdateEvent::delta(&event),
                    scale: event.scale(),
                    rotation: event.rotation(),
                },
            ),
            InputEvent::GesturePinchEnd { event } => pointer.gesture_pinch_end(
                self,
                &GesturePinchEndEvent {
                    serial,
                    time: Event::time(&event),
                    cancelled: event.cancelled(),
                },
            ),
            InputEvent::GestureHoldBegin { event } => pointer.gesture_hold_begin(
                self,
                &GestureHoldBeginEvent {
                    serial,
                    time: Event::time(&event),
                    fingers: event.fingers(),
                },
            ),
            InputEvent::GestureHoldEnd { event } => pointer.gesture_hold_end(
                self,
                &GestureHoldEndEvent {
                    serial,
                    time: Event::time(&event),
                    cancelled: event.cancelled(),
                },
            ),
            _ => {}
        }
    }

    /// Ends it as cancelled.
    pub fn cancel_client_gesture(&mut self) {
        let Some(kind) = self.pointers.client_gesture.take() else {
            return;
        };
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let time = smithay::backend::input::InputTime::now();
        let cancelled = true;
        match kind {
            Gesture::Swipe => pointer.gesture_swipe_end(
                self,
                &GestureSwipeEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
            Gesture::Pinch => pointer.gesture_pinch_end(
                self,
                &GesturePinchEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
            Gesture::Hold => pointer.gesture_hold_end(
                self,
                &GestureHoldEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
        }
    }

    /// Takes a swipe begun with `[gestures] fingers` and nothing holding the input; false for
    /// events that go to the client.
    fn keep_swipe<B: InputBackend>(&mut self, event: &InputEvent<B>) -> bool {
        match event {
            InputEvent::GestureSwipeBegin { event } => {
                let g = self.config.gestures;
                let free = !self.inputproto.gated()
                    && !self.console_holds_input()
                    && self.switcher.panel.is_none()
                    && !self.panels.takes_pointer();
                if g.enabled && free && event.fingers() == g.fingers {
                    self.overview_fade_settle();
                    self.pointers.swipe = Some(KeptSwipe {
                        tracker: crate::gestures::Tracker::new(
                            g,
                            self.config.touchpad.pointer.natural_scroll,
                        ),
                        overview_was_open: self.overview.view.is_some(),
                    });
                    return true;
                }
                self.pointers.swipe = None;
                false
            }
            InputEvent::GestureSwipeUpdate { event } => match self.pointers.swipe.as_mut() {
                Some(k) => {
                    let d = GestureSwipeUpdateEvent::delta(event);
                    let moved = k
                        .tracker
                        .update(d.x, d.y, u64::from(Event::time(event).millis()));
                    let was_open = k.overview_was_open;
                    if let Some((axis, p)) = moved {
                        self.swipe_moved(axis, p, was_open);
                    }
                    true
                }
                None => false,
            },
            InputEvent::GestureSwipeEnd { event } => match self.pointers.swipe.take() {
                Some(k) => {
                    let ms = u64::from(Event::time(event).millis());
                    if let Some(r) = k.tracker.release(ms, event.cancelled()) {
                        self.swipe_released(r, k.overview_was_open);
                    }
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    fn swipe_moved(&mut self, axis: crate::gestures::Axis, p: f64, was_open: bool) {
        use crate::gestures::Axis;
        if self.console_holds_input() {
            return;
        }
        match axis {
            Axis::Horizontal => {
                self.desktop_drag(p);
            }
            Axis::Vertical if was_open => self.set_overview_fade((1.0 + p).clamp(0.0, 1.0) as f32),
            Axis::Vertical => {
                if p > 0.0 && self.overview.view.is_none() {
                    self.open_overview();
                }
                self.set_overview_fade(p.clamp(0.0, 1.0) as f32);
            }
        }
    }

    /// A kept swipe ended at progress `p` along `axis`: commit the way `p`
    /// points or not (`gestures::Tracker::release`). Without a rendered slide, a commit switches here.
    fn swipe_released(
        &mut self,
        (axis, p, commit): (crate::gestures::Axis, f64, bool),
        was_open: bool,
    ) {
        use crate::desktops::Step;
        use crate::gestures::Axis;
        if self.console_holds_input() {
            self.drop_kept_swipe();
            return;
        }
        match axis {
            Axis::Horizontal => {
                if !self.desktop_drag_end(commit) && commit {
                    let step = if p > 0.0 { Step::Next } else { Step::Prev };
                    self.step_desktop(step, false);
                }
            }
            Axis::Vertical => {
                let close = if was_open {
                    commit && p < 0.0
                } else {
                    !(commit && p > 0.0)
                };
                self.overview_fade_to(!close);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct KeptSwipe {
    tracker: crate::gestures::Tracker,
    overview_was_open: bool,
}

impl KeptSwipe {
    /// Whether the overview was open when this swipe began, if the swipe fades it.
    pub(crate) fn fading_overview(&self) -> Option<bool> {
        let (axis, _) = self.tracker.progress()?;
        (axis == crate::gestures::Axis::Vertical).then_some(self.overview_was_open)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn scaled_v120_carries_what_rounding_leaves() {
        let mut c = super::V120Carry::default();
        let wheel = smithay::backend::input::AxisSource::Wheel;
        let take = |c: &mut super::V120Carry, source, axis: usize, v120: f64| {
            let sent = c.peek(source, axis, v120);
            let mut both = [None; 2];
            both[axis] = Some(v120);
            c.commit(source, both);
            sent
        };
        let sent: i32 = (0..8).map(|_| take(&mut c, wheel, 1, 15.0 * 0.1)).sum();
        assert_eq!(sent, 12, "8 events of 1.5");
        let small: i32 = (0..4).map(|_| take(&mut c, wheel, 0, 0.4)).sum();
        assert_eq!(small, 2, "four of 0.4");
        let finger = smithay::backend::input::AxisSource::Finger;
        assert_eq!(take(&mut c, finger, 0, 0.4), 0, "a new source owes nothing");
    }

    #[test]
    fn a_v120_peeked_but_not_committed_leaves_the_carry_alone() {
        let mut c = super::V120Carry::default();
        let wheel = smithay::backend::input::AxisSource::Wheel;
        assert_eq!(c.peek(wheel, 1, 60.0), 60);
        c.commit(wheel, [None, Some(60.4)]);
        for _ in 0..3 {
            assert_eq!(c.peek(wheel, 1, 60.4), 61, "a bound notch is only peeked");
        }
        c.commit(wheel, [None, Some(60.4)]);
        assert_eq!(
            c.peek(wheel, 1, 60.4),
            60,
            "two sent notches of 60.4 left -0.2"
        );
        assert_eq!(c.peek(wheel, 0, 0.4), 0, "the other axis owes nothing");
    }

    use super::*;

    fn touchpad() -> Caps {
        Caps {
            tap_fingers: 3,
            accel: true,
            accel_profiles: vec![AccelProfile::Flat, AccelProfile::Adaptive],
            scroll_methods: vec![ScrollMethod::TwoFinger, ScrollMethod::Edge],
            natural: true,
            dwt: true,
            middle: false,
            left_handed: true,
            send_events: SendEventsMode::DISABLED | SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE,
            click_methods: vec![ClickMethod::ButtonAreas, ClickMethod::Clickfinger],
            click_default: Some(ClickMethod::ButtonAreas),
        }
    }

    fn mouse() -> Caps {
        Caps {
            tap_fingers: 0,
            accel: true,
            accel_profiles: vec![AccelProfile::Flat, AccelProfile::Adaptive],
            scroll_methods: Vec::new(),
            natural: true,
            dwt: false,
            middle: true,
            left_handed: true,
            send_events: SendEventsMode::DISABLED,
            click_methods: Vec::new(),
            click_default: None,
        }
    }

    #[test]
    fn defaults_are_tap_two_finger_scroll_and_adaptive() {
        let cfg = Config::default();
        assert_eq!(
            plan(&cfg, &touchpad()),
            Plan {
                speed: Some(0.0),
                profile: Some(AccelProfile::Adaptive),
                natural: Some(false),
                tap: Some(true),
                tap_map: Some(TapButtonMap::LeftRightMiddle),
                scroll: Some(ScrollMethod::TwoFinger),
                dwt: Some(true),
                middle: None,
                left_handed: Some(false),
                send_events: Some(SendEventsMode::ENABLED),
                click: Some(ClickMethod::ButtonAreas),
            }
        );
        assert_eq!(
            plan(&cfg, &mouse()),
            Plan {
                speed: Some(0.0),
                profile: Some(AccelProfile::Adaptive),
                natural: Some(false),
                middle: Some(false),
                left_handed: Some(false),
                ..Plan::default()
            }
        );
    }

    #[test]
    fn a_mouse_takes_its_own_section() {
        let mut cfg = Config::default();
        cfg.mouse.speed = -0.5;
        cfg.mouse.acceleration = false;
        cfg.mouse.natural_scroll = true;
        cfg.touchpad.pointer.speed = 0.5;
        let m = plan(&cfg, &mouse());
        assert_eq!(m.speed, Some(-0.5));
        assert_eq!(m.profile, Some(AccelProfile::Flat));
        assert_eq!(m.natural, Some(true));
        let t = plan(&cfg, &touchpad());
        assert_eq!(t.speed, Some(0.5));
        assert_eq!(t.profile, Some(AccelProfile::Adaptive));
        assert_eq!(t.natural, Some(false));
        cfg.touchpad.pointer.natural_scroll = true;
        assert_eq!(plan(&cfg, &touchpad()).natural, Some(true));
    }

    #[test]
    fn gestures_off_pick_the_other_libinput_option() {
        let mut cfg = Config::default();
        cfg.touchpad.tap_to_click = false;
        cfg.touchpad.two_finger_scroll = false;
        cfg.touchpad.two_finger_tap_right_click = false;
        cfg.touchpad.disable_while_typing = false;
        let t = plan(&cfg, &touchpad());
        assert_eq!(t.tap, Some(false));
        assert_eq!(t.tap_map, Some(TapButtonMap::LeftMiddleRight));
        assert_eq!(t.scroll, Some(ScrollMethod::Edge));
        assert_eq!(t.dwt, Some(false));
    }

    #[test]
    fn unsupported_options_are_left_alone() {
        let mut cfg = Config::default();
        cfg.touchpad.two_finger_scroll = false;
        cfg.mouse.acceleration = false;
        let caps = Caps {
            tap_fingers: 1,
            accel: true,
            accel_profiles: vec![AccelProfile::Flat, AccelProfile::Adaptive],
            scroll_methods: vec![ScrollMethod::TwoFinger],
            natural: false,
            dwt: false,
            middle: false,
            left_handed: false,
            send_events: SendEventsMode::empty(),
            click_methods: Vec::new(),
            click_default: None,
        };
        let t = plan(&cfg, &caps);
        assert_eq!(t.tap_map, None, "one finger has no map");
        assert_eq!(t.scroll, None, "no edge scrolling to fall back on");
        assert_eq!(t.dwt, None, "no keyboard paired with the pad");
        let caps = Caps {
            accel_profiles: vec![AccelProfile::Adaptive],
            ..mouse()
        };
        assert_eq!(plan(&cfg, &caps).profile, None);
        let caps = Caps {
            accel: false,
            natural: false,
            middle: false,
            left_handed: false,
            ..mouse()
        };
        assert_eq!(plan(&cfg, &caps), Plan::default());
        cfg.touchpad.enabled = false;
        cfg.touchpad.click_method = config::ClickMethod::Clickfinger;
        let pad = Caps {
            tap_fingers: 1,
            send_events: SendEventsMode::empty(),
            ..caps
        };
        let t = plan(&cfg, &pad);
        assert_eq!(
            t.send_events, None,
            "a pad libinput cannot turn off stays on"
        );
        assert_eq!(t.click, None, "a pad without clickfinger keeps its click");
    }

    #[test]
    fn a_touchpad_turned_off_or_off_beside_a_mouse_picks_its_send_events_mode() {
        let mut cfg = Config::default();
        cfg.touchpad.disable_with_mouse = true;
        assert_eq!(
            plan(&cfg, &touchpad()).send_events,
            Some(SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE)
        );
        cfg.touchpad.enabled = false;
        assert_eq!(
            plan(&cfg, &touchpad()).send_events,
            Some(SendEventsMode::DISABLED),
            "off wins over off beside a mouse"
        );
        assert_eq!(plan(&cfg, &mouse()).send_events, None, "a mouse stays on");
        cfg.touchpad.enabled = true;
        let only_off = Caps {
            send_events: SendEventsMode::DISABLED,
            ..touchpad()
        };
        assert_eq!(
            plan(&cfg, &only_off).send_events,
            Some(SendEventsMode::ENABLED),
            "a pad that cannot tell a mouse is plugged in stays on"
        );
    }

    #[test]
    fn the_click_method_is_set_or_goes_back_to_the_pads_default() {
        let mut cfg = Config::default();
        cfg.touchpad.click_method = config::ClickMethod::Clickfinger;
        assert_eq!(
            plan(&cfg, &touchpad()).click,
            Some(ClickMethod::Clickfinger)
        );
        cfg.touchpad.click_method = config::ClickMethod::Areas;
        let apple = Caps {
            click_default: Some(ClickMethod::Clickfinger),
            ..touchpad()
        };
        assert_eq!(plan(&cfg, &apple).click, Some(ClickMethod::ButtonAreas));
        cfg.touchpad.click_method = config::ClickMethod::Default;
        assert_eq!(plan(&cfg, &apple).click, Some(ClickMethod::Clickfinger));
    }

    #[test]
    fn middle_emulation_follows_each_section() {
        let mut cfg = Config::default();
        cfg.mouse.middle_emulation = true;
        let pad = Caps {
            middle: true,
            ..touchpad()
        };
        assert_eq!(plan(&cfg, &mouse()).middle, Some(true));
        assert_eq!(plan(&cfg, &pad).middle, Some(false));
        cfg.touchpad.pointer.middle_emulation = true;
        assert_eq!(plan(&cfg, &pad).middle, Some(true));
    }

    #[test]
    fn left_handed_follows_each_section_on_a_device_that_can_swap() {
        let mut cfg = Config::default();
        cfg.mouse.left_handed = true;
        assert_eq!(plan(&cfg, &mouse()).left_handed, Some(true));
        assert_eq!(plan(&cfg, &touchpad()).left_handed, Some(false));
        cfg.touchpad.pointer.left_handed = true;
        assert_eq!(plan(&cfg, &touchpad()).left_handed, Some(true));
        let fixed = Caps {
            left_handed: false,
            ..mouse()
        };
        assert_eq!(
            plan(&cfg, &fixed).left_handed,
            None,
            "a device without the swap is left alone"
        );
    }

    #[test]
    fn scroll_speed_is_the_touchpads_for_fingers_and_the_mouses_for_the_rest() {
        let mut cfg = Config::default();
        cfg.mouse.scroll_speed = 2.0;
        cfg.touchpad.pointer.scroll_speed = 0.5;
        assert_eq!(scroll_speed(&cfg, AxisSource::Finger), 0.5);
        for source in [
            AxisSource::Wheel,
            AxisSource::WheelTilt,
            AxisSource::Continuous,
        ] {
            assert_eq!(scroll_speed(&cfg, source), 2.0, "{source:?}");
        }
    }

    fn four_desktops(natural: bool) -> crate::config::Config {
        let mut cfg = crate::config::Config {
            base: repriseconf::config::Config {
                workspaces: 4,
                ..Default::default()
            },
            ..Default::default()
        };
        cfg.touchpad.pointer.natural_scroll = natural;
        cfg
    }

    fn rightward() -> [(f64, f64); 6] {
        [(60.0, 0.0); 6]
    }

    fn leftward() -> [(f64, f64); 6] {
        [(-60.0, 0.0); 6]
    }

    #[test]
    fn a_desktop_swipe_goes_the_way_two_finger_scrolling_does() {
        for (natural, next, prev) in [
            (false, rightward(), leftward()),
            (true, leftward(), rightward()),
        ] {
            let mut h = crate::harness::Harness::with_config(four_desktops(natural));
            h.output("TEST-1", 1024, 768);
            h.swipe(3, &prev);
            assert_eq!(
                h.state.desktops.current, 0,
                "natural_scroll {natural}: no desktop before the first"
            );
            h.swipe(3, &next);
            assert_eq!(
                h.state.desktops.current, 1,
                "natural_scroll {natural}: the next desktop"
            );
            h.swipe(3, &next);
            assert_eq!(
                h.state.desktops.current, 2,
                "natural_scroll {natural}: the one after"
            );
            h.swipe(3, &prev);
            assert_eq!(
                h.state.desktops.current, 1,
                "natural_scroll {natural}: back one"
            );
            h.swipe(3, &[(0.0, -60.0); 6]);
            assert!(
                h.state.overview.view.is_some(),
                "natural_scroll {natural}: up opens the overview"
            );
        }
    }

    #[test]
    fn a_swipe_under_the_open_overview_steps_the_same_way() {
        for (natural, next) in [(false, rightward()), (true, leftward())] {
            let mut h = crate::harness::Harness::with_config(four_desktops(natural));
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            h.map_toplevel(&mut c, "test.app", 400, 300);
            h.state.open_overview();
            assert!(h.state.overview.view.is_some(), "the overview opens");
            h.swipe(3, &next);
            assert_eq!(
                h.state.desktops.current, 1,
                "natural_scroll {natural}: the next desktop"
            );
            assert!(
                h.state.overview.view.is_some(),
                "natural_scroll {natural}: the overview stays open"
            );
        }
    }

    #[test]
    fn a_reloaded_natural_scroll_turns_the_next_swipe_around() {
        let mut h = crate::harness::Harness::with_config(four_desktops(false));
        h.output("TEST-1", 1024, 768);
        h.swipe(3, &rightward());
        assert_eq!(h.state.desktops.current, 1);
        crate::configwatch::reload(&mut h.state, four_desktops(true));
        h.swipe(3, &rightward());
        assert_eq!(
            h.state.desktops.current, 0,
            "right now goes to the desktop before"
        );
    }

    #[test]
    fn the_touchpad_key_flips_the_pad_and_on_or_off_set_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_touchpad(None);
        assert!(!h.state.config.touchpad.enabled, "the toggle turns it off");
        h.state.set_touchpad(Some(false));
        assert!(!h.state.config.touchpad.enabled, "off stays off");
        h.state.set_touchpad(None);
        assert!(
            h.state.config.touchpad.enabled,
            "the toggle turns it back on"
        );
        h.state.set_touchpad(Some(true));
        assert!(h.state.config.touchpad.enabled);
    }
}
