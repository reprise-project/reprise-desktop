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
    /// The part of a 120th of a notch, horizontal and vertical, that rounding held back.
    pub v120: [f64; 2],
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

#[derive(Debug, PartialEq)]
struct Plan {
    speed: f64,
    profile: AccelProfile,
    natural: bool,
    middle: bool,
    left_handed: bool,
    pad: Option<PadPlan>,
}

#[derive(Debug, PartialEq)]
struct PadPlan {
    tap: bool,
    tap_map: TapButtonMap,
    scroll: ScrollMethod,
    dwt: bool,
    /// None is the pad's own default.
    click: Option<ClickMethod>,
    send_events: SendEventsMode,
}

fn plan(cfg: &Config, pad: bool) -> Plan {
    let tp = &cfg.touchpad;
    let pointer: &PointerConfig = if pad { &tp.pointer } else { &cfg.mouse };
    Plan {
        speed: pointer.speed,
        profile: if pointer.acceleration { AccelProfile::Adaptive } else { AccelProfile::Flat },
        natural: pointer.natural_scroll,
        middle: pointer.middle_emulation,
        left_handed: pointer.left_handed,
        pad: pad.then_some(PadPlan {
            tap: tp.tap_to_click,
            tap_map: if tp.two_finger_tap_right_click {
                TapButtonMap::LeftRightMiddle
            } else {
                TapButtonMap::LeftMiddleRight
            },
            scroll: if tp.two_finger_scroll { ScrollMethod::TwoFinger } else { ScrollMethod::Edge },
            dwt: tp.disable_while_typing,
            click: match tp.click_method {
                config::ClickMethod::Default => None,
                config::ClickMethod::Areas => Some(ClickMethod::ButtonAreas),
                config::ClickMethod::Clickfinger => Some(ClickMethod::Clickfinger),
            },
            send_events: if !tp.enabled {
                SendEventsMode::DISABLED
            } else if tp.disable_with_mouse {
                SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE
            } else {
                SendEventsMode::ENABLED
            },
        }),
    }
}

/// libinput refuses each setting that `d` lacks and leaves it as it was.
fn apply(cfg: &Config, d: &mut Device) {
    let plan = plan(cfg, d.config_tap_finger_count() > 0);
    let _ = d.config_accel_set_speed(plan.speed);
    let _ = d.config_accel_set_profile(plan.profile);
    let _ = d.config_scroll_set_natural_scroll_enabled(plan.natural);
    let _ = d.config_middle_emulation_set_enabled(plan.middle);
    let _ = d.config_left_handed_set(plan.left_handed);
    if let Some(pad) = &plan.pad {
        let _ = d.config_tap_set_enabled(pad.tap);
        let _ = d.config_tap_set_button_map(pad.tap_map);
        let _ = d.config_scroll_set_method(pad.scroll);
        let _ = d.config_dwt_set_enabled(pad.dwt);
        if let Some(click) = pad.click.or_else(|| d.config_click_default_method()) {
            let _ = d.config_click_set_method(click);
        }
        // A pad that cannot tell a mouse is plugged in stays on.
        if d.config_send_events_set_mode(pad.send_events).is_err() && cfg.touchpad.enabled {
            let _ = d.config_send_events_set_mode(SendEventsMode::ENABLED);
        }
    }
    log::info!("{} {}: {plan:?}", if plan.pad.is_some() { "touchpad" } else { "mouse" }, d.name());
}

/// A finger's scroll takes the touchpad's `scroll_speed`, a wheel's or a button scroll the mouse's.
pub fn scroll_speed(cfg: &Config, source: AxisSource) -> f64 {
    match source {
        AxisSource::Finger => cfg.touchpad.pointer.scroll_speed,
        _ => cfg.mouse.scroll_speed,
    }
}

/// The whole 120ths of a notch in `v120` and in what the turns before left in `rest`. A client
/// hears nothing of a turn sent as none.
pub fn whole_120ths(rest: &mut f64, v120: f64) -> i32 {
    let total = *rest + v120;
    *rest = total - total.round();
    total.round() as i32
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
            Gesture::Swipe => {
                pointer.gesture_swipe_end(self, &GestureSwipeEndEvent { serial, time, cancelled })
            }
            Gesture::Pinch => {
                pointer.gesture_pinch_end(self, &GesturePinchEndEvent { serial, time, cancelled })
            }
            Gesture::Hold => {
                pointer.gesture_hold_end(self, &GestureHoldEndEvent { serial, time, cancelled })
            }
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
                    let moved = k.tracker.update(d.x, d.y, u64::from(Event::time(event).millis()));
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
                let close = if was_open { commit && p < 0.0 } else { !(commit && p > 0.0) };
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
    use super::*;

    #[test]
    fn scaled_v120_carries_what_rounding_leaves() {
        let mut rest = 0.0;
        let sent: i32 = (0..8).map(|_| whole_120ths(&mut rest, 15.0 * 0.1)).sum();
        assert_eq!(sent, 12, "8 events of 1.5");
        let small: i32 = (0..4).map(|_| whole_120ths(&mut rest, 0.4)).sum();
        assert_eq!(small, 2, "four of 0.4");
    }

    #[test]
    fn a_mouse_and_a_touchpad_take_their_own_sections() {
        let mut cfg = Config::default();
        cfg.mouse = PointerConfig {
            speed: -0.5,
            acceleration: false,
            natural_scroll: true,
            middle_emulation: true,
            left_handed: true,
            ..cfg.mouse
        };
        cfg.touchpad.pointer.speed = 0.5;
        let [mouse, pad] = [
            Plan {
                speed: -0.5,
                profile: AccelProfile::Flat,
                natural: true,
                middle: true,
                left_handed: true,
                pad: None,
            },
            Plan {
                speed: 0.5,
                profile: AccelProfile::Adaptive,
                natural: false,
                middle: false,
                left_handed: false,
                pad: None,
            },
        ];
        assert_eq!(plan(&cfg, false), mouse);
        assert_eq!(Plan { pad: None, ..plan(&cfg, true) }, pad);
        let base = &mut cfg.base;
        std::mem::swap(&mut base.mouse, &mut base.touchpad.pointer);
        assert_eq!(plan(&cfg, false), pad);
        assert_eq!(Plan { pad: None, ..plan(&cfg, true) }, mouse);
    }

    #[test]
    fn each_switch_of_the_touchpad_picks_its_libinput_option() {
        let mut cfg = Config::default();
        assert_eq!(
            plan(&cfg, true).pad,
            Some(PadPlan {
                tap: true,
                tap_map: TapButtonMap::LeftRightMiddle,
                scroll: ScrollMethod::TwoFinger,
                dwt: true,
                click: None,
                send_events: SendEventsMode::ENABLED,
            })
        );
        cfg.touchpad.tap_to_click = false;
        cfg.touchpad.two_finger_scroll = false;
        cfg.touchpad.two_finger_tap_right_click = false;
        cfg.touchpad.disable_while_typing = false;
        cfg.touchpad.click_method = config::ClickMethod::Clickfinger;
        cfg.touchpad.disable_with_mouse = true;
        assert_eq!(
            plan(&cfg, true).pad,
            Some(PadPlan {
                tap: false,
                tap_map: TapButtonMap::LeftMiddleRight,
                scroll: ScrollMethod::Edge,
                dwt: false,
                click: Some(ClickMethod::Clickfinger),
                send_events: SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE,
            })
        );
        cfg.touchpad.click_method = config::ClickMethod::Areas;
        cfg.touchpad.enabled = false;
        let pad = plan(&cfg, true).pad.unwrap();
        assert_eq!(pad.click, Some(ClickMethod::ButtonAreas));
        assert_eq!(pad.send_events, SendEventsMode::DISABLED, "off wins over off beside a mouse");
    }

    #[test]
    fn scroll_speed_is_the_touchpads_for_fingers_and_the_mouses_for_the_rest() {
        let mut cfg = Config::default();
        cfg.mouse.scroll_speed = 2.0;
        cfg.touchpad.pointer.scroll_speed = 0.5;
        assert_eq!(scroll_speed(&cfg, AxisSource::Finger), 0.5);
        for source in [AxisSource::Wheel, AxisSource::WheelTilt, AxisSource::Continuous] {
            assert_eq!(scroll_speed(&cfg, source), 2.0, "{source:?}");
        }
    }

    fn four_desktops(natural: bool) -> crate::config::Config {
        let mut cfg = crate::config::Config {
            base: repriseconf::config::Config { workspaces: 4, ..Default::default() },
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
        for (natural, next, prev) in
            [(false, rightward(), leftward()), (true, leftward(), rightward())]
        {
            let mut h = crate::harness::Harness::with_config(four_desktops(natural));
            h.output("TEST-1", 1024, 768);
            h.swipe(3, &prev);
            assert_eq!(
                h.state.desktops.current, 0,
                "natural_scroll {natural}: no desktop before the first"
            );
            h.swipe(3, &next);
            assert_eq!(h.state.desktops.current, 1, "natural_scroll {natural}: the next desktop");
            h.swipe(3, &next);
            assert_eq!(h.state.desktops.current, 2, "natural_scroll {natural}: the one after");
            h.swipe(3, &prev);
            assert_eq!(h.state.desktops.current, 1, "natural_scroll {natural}: back one");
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
            assert_eq!(h.state.desktops.current, 1, "natural_scroll {natural}: the next desktop");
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
        assert_eq!(h.state.desktops.current, 0, "right now goes to the desktop before");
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
        assert!(h.state.config.touchpad.enabled, "the toggle turns it back on");
        h.state.set_touchpad(Some(true));
        assert!(h.state.config.touchpad.enabled);
    }
}
