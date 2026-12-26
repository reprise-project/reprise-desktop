//! A touchscreen whose taps go through `State::process_input` like libinput's, and the backend it
//! shares with the test touchpad.

use smithay::backend::input::{
    AbsolutePositionEvent, Device, DeviceCapability, Event, InputBackend, InputEvent, InputTime,
    TouchCancelEvent, TouchDownEvent, TouchEvent, TouchFrameEvent, TouchMotionEvent, TouchSlot,
    TouchUpEvent, UnusedEvent,
};

use super::touchpad::Swipe;
use super::{Harness, TestClient};

pub struct TestInput;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TestDevice {
    Touchpad,
    Touchscreen,
}

impl Device for TestDevice {
    fn id(&self) -> String {
        self.name()
    }

    fn name(&self) -> String {
        format!("test {self:?}")
    }

    fn has_capability(&self, capability: DeviceCapability) -> bool {
        capability
            == match self {
                TestDevice::Touchpad => DeviceCapability::Gesture,
                TestDevice::Touchscreen => DeviceCapability::Touch,
            }
    }

    fn usb_id(&self) -> Option<(u32, u32)> {
        None
    }

    fn syspath(&self) -> Option<std::path::PathBuf> {
        None
    }
}

/// `x` and `y` are 0..1 across the screen.
pub struct Finger {
    slot: u32,
    x: f64,
    y: f64,
}

impl Event<TestInput> for Finger {
    fn time(&self) -> InputTime {
        InputTime::now()
    }

    fn device(&self) -> TestDevice {
        TestDevice::Touchscreen
    }
}

impl TouchEvent<TestInput> for Finger {
    fn slot(&self) -> TouchSlot {
        TouchSlot::from(Some(self.slot))
    }
}

impl AbsolutePositionEvent<TestInput> for Finger {
    fn x(&self) -> f64 {
        self.x
    }

    fn y(&self) -> f64 {
        self.y
    }

    fn x_transformed(&self, width: i32) -> f64 {
        self.x * f64::from(width)
    }

    fn y_transformed(&self, height: i32) -> f64 {
        self.y * f64::from(height)
    }
}

impl TouchDownEvent<TestInput> for Finger {}
impl TouchUpEvent<TestInput> for Finger {}
impl TouchMotionEvent<TestInput> for Finger {}
impl TouchCancelEvent<TestInput> for Finger {}
impl TouchFrameEvent<TestInput> for Finger {}

impl InputBackend for TestInput {
    type Device = TestDevice;

    type KeyboardKeyEvent = UnusedEvent;
    type PointerAxisEvent = UnusedEvent;
    type PointerButtonEvent = UnusedEvent;
    type PointerMotionEvent = UnusedEvent;
    type PointerMotionAbsoluteEvent = UnusedEvent;

    type GestureSwipeBeginEvent = Swipe;
    type GestureSwipeUpdateEvent = Swipe;
    type GestureSwipeEndEvent = Swipe;
    type GesturePinchBeginEvent = UnusedEvent;
    type GesturePinchUpdateEvent = UnusedEvent;
    type GesturePinchEndEvent = UnusedEvent;
    type GestureHoldBeginEvent = UnusedEvent;
    type GestureHoldEndEvent = UnusedEvent;

    type TouchDownEvent = Finger;
    type TouchUpEvent = Finger;
    type TouchMotionEvent = Finger;
    type TouchCancelEvent = Finger;
    type TouchFrameEvent = Finger;
    type TabletToolAxisEvent = UnusedEvent;
    type TabletToolProximityEvent = UnusedEvent;
    type TabletToolTipEvent = UnusedEvent;
    type TabletToolButtonEvent = UnusedEvent;
    type TabletPadButtonEvent = UnusedEvent;
    type TabletPadRingEvent = UnusedEvent;
    type TabletPadStripEvent = UnusedEvent;

    type SwitchToggleEvent = UnusedEvent;

    type SpecialEvent = UnusedEvent;
}

impl Harness {
    /// Spanning the layout; the seat offers wl_touch from now on.
    pub fn add_touchscreen(&mut self) {
        self.state.touch_added(&TestDevice::Touchscreen);
    }

    /// At a layout point.
    pub fn tap(&mut self, x: f64, y: f64) {
        self.finger_down(0, x, y);
        self.finger_up(0);
    }

    /// At a layout point; down until [`Harness::finger_up`].
    pub fn finger_down(&mut self, slot: u32, x: f64, y: f64) {
        self.touch(slot, Some((x, y)), |event| InputEvent::TouchDown { event });
    }

    /// To a layout point.
    pub fn finger_to(&mut self, slot: u32, x: f64, y: f64) {
        self.touch(slot, Some((x, y)), |event| InputEvent::TouchMotion { event });
    }

    /// As libinput cancels a palm.
    pub fn finger_cancel(&mut self, slot: u32) {
        self.touch(slot, None, |event| InputEvent::TouchCancel { event });
    }

    pub fn finger_up(&mut self, slot: u32) {
        self.touch(slot, None, |event| InputEvent::TouchUp { event });
    }

    /// `event` and its frame, at a layout point or, for an event that carries none, None.
    fn touch(
        &mut self,
        slot: u32,
        at: Option<(f64, f64)>,
        event: impl FnOnce(Finger) -> InputEvent<TestInput>,
    ) {
        let area = self.state.absolute_area().to_f64();
        let (x, y) = at.map_or((0.0, 0.0), |(x, y)| {
            ((x - area.loc.x) / area.size.w, (y - area.loc.y) / area.size.h)
        });
        let finger = || Finger { slot, x, y };
        self.state.process_input(event(finger()));
        self.state.process_input::<TestInput>(InputEvent::TouchFrame { event: finger() });
        self.dispatch();
    }
}

impl TestClient {
    /// Once the seat offers it ([`Harness::add_touchscreen`]).
    pub fn bind_touch(&mut self) {
        let qh = self.qh();
        let touch = self.seat().get_touch(&qh, ());
        self.side.touch = Some(touch);
    }
}
