//! The InputCapture portal's barriers and its active capture. While one is active the physical
//! pointer and keyboard go to its receiver EIS client.

use std::time::{Duration, Instant};

use reprisebus::inputlimits::BARRIERS;
use smithay::{
    backend::input::{ButtonState, InputTime, KeyState},
    input::pointer::{AxisFrame, CursorImageStatus},
    reexports::wayland_server::Resource,
    utils::{Logical, Point, SERIAL_COUNTER},
};

use crate::compositor::State;
use crate::eis::{Devices, EisId};
use crate::inputproto::proto::reprise_input_capture_v1::RepriseInputCaptureV1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Barrier {
    pub id: u32,
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
}

impl Barrier {
    /// Axis aligned; a single pixel counts as vertical.
    pub fn is_valid(&self) -> bool {
        self.x1 == self.x2 || self.y1 == self.y2
    }
}

/// The point to clamp the cursor on when the move crosses `b`. A vertical barrier at x is the left
/// edge of column x: a rightward move stops on column x - 1, a leftward one on x. Horizontal is the
/// same with rows.
pub fn crossing(from: (f64, f64), to: (f64, f64), b: &Barrier) -> Option<(f64, f64)> {
    let level = b.x1 != b.x2;
    let turned = |(x, y)| if level { (y, x) } else { (x, y) };
    let ((fx, fy), (tx, ty)) = (turned(from), turned(to));
    let ends = [(b.x1, b.y1), (b.x2, b.y2)].map(|(x, y)| turned((f64::from(x), f64::from(y))));
    let x = ends[0].0;
    let (lo, hi) = (ends[0].1.min(ends[1].1), ends[0].1.max(ends[1].1) + 1.0);
    if (fx < x) == (tx < x) {
        return None;
    }
    let y = fy + (x - fx) / (tx - fx) * (ty - fy);
    if y < lo || y >= hi {
        return None;
    }
    Some(turned((if tx > fx { x - 1.0 } else { x }, y)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureId(u64);

pub struct Capture {
    id: CaptureId,
    pub barriers: Vec<Barrier>,
    pub enabled: bool,
    pub receiver: Option<EisId>,
    resource: RepriseInputCaptureV1,
    /// Evdev codes sent pressed and not yet released; ending the capture releases them.
    forwarded_keys: Vec<u32>,
    forwarded_buttons: Vec<u32>,
    stall: Stall,
}

/// A receiver that leaves its socket full this long loses the capture: reis queues unwritten data
/// without bound.
const STALL_LIMIT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Stall(Option<Instant>);

impl Stall {
    fn record(&mut self, drained: bool, now: Instant) -> bool {
        if drained {
            self.0 = None;
            return false;
        }
        now.duration_since(*self.0.get_or_insert(now)) >= STALL_LIMIT
    }
}

pub struct Active {
    pub capture: CaptureId,
    pub activation_id: u32,
}

#[derive(Default)]
pub struct CaptureState {
    captures: Vec<Capture>,
    pub active: Option<Active>,
    next_activation: u32,
    next_id: u64,
    /// Held on this desktop: an activation releases them before the receiver gets the pointer.
    local_buttons: Vec<u32>,
}

impl CaptureState {
    pub fn get(&self, id: CaptureId) -> Option<&Capture> {
        self.captures.iter().find(|c| c.id == id)
    }

    pub fn get_mut(&mut self, id: CaptureId) -> Option<&mut Capture> {
        self.captures.iter_mut().find(|c| c.id == id)
    }

    pub fn next_id(&mut self) -> CaptureId {
        self.next_id += 1;
        CaptureId(self.next_id)
    }

    pub fn create(&mut self, id: CaptureId, resource: RepriseInputCaptureV1) {
        self.captures.push(Capture {
            id,
            barriers: Vec::new(),
            enabled: false,
            receiver: None,
            resource,
            forwarded_keys: Vec::new(),
            forwarded_buttons: Vec::new(),
            stall: Stall::default(),
        });
    }

    pub fn count_for_client(&self, resource: &impl Resource) -> usize {
        let id = resource.id();
        (self.captures.iter()).filter(|c| c.resource.id().same_client_as(&id)).count()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added {
    Ok,
    Invalid,
    TooMany,
}

pub fn add_barrier(barriers: &mut Vec<Barrier>, b: Barrier) -> Added {
    if !b.is_valid() {
        return Added::Invalid;
    }
    if barriers.len() >= BARRIERS {
        return Added::TooMany;
    }
    barriers.push(b);
    Added::Ok
}

/// An `activation_id` of None means "whatever is active".
fn release_applies(
    (active_cap, active_id): (CaptureId, u32),
    cap: CaptureId,
    activation_id: Option<u32>,
) -> bool {
    active_cap == cap && activation_id.is_none_or(|id| id == active_id)
}

fn hold(held: &mut Vec<u32>, code: u32, pressed: bool) {
    if pressed && !held.contains(&code) {
        held.push(code);
    } else if !pressed {
        held.retain(|&x| x != code);
    }
}

fn release_forwarded(d: &Devices, keys: Vec<u32>, buttons: Vec<u32>, time_us: u64) {
    if let Some(dev) = &d.pointer
        && let Some(b) = dev.interface::<reis::eis::Button>()
        && !buttons.is_empty()
    {
        for button in buttons {
            b.button(button, reis::eis::button::ButtonState::Released);
        }
        dev.frame(time_us);
    }
    if let Some(dev) = &d.keyboard
        && let Some(k) = dev.interface::<reis::eis::Keyboard>()
        && !keys.is_empty()
    {
        for key in keys {
            k.key(key, reis::eis::keyboard::KeyState::Released);
        }
        dev.frame(time_us);
    }
}

impl State {
    fn capture_devices(&self, cap: CaptureId) -> Option<&Devices> {
        let receiver = self.inputproto.capture.get(cap)?.receiver?;
        self.inputproto.eis.get(receiver)?.devices.as_ref()
    }

    fn monotonic_us(&self) -> u64 {
        self.now().as_micros() as u64
    }

    pub fn capture_destroy(&mut self, cap: CaptureId) {
        self.capture_release(cap, None, None);
        let receiver = self.inputproto.capture.get_mut(cap).and_then(|c| c.receiver.take());
        if let Some(r) = receiver {
            if let Some(c) = self.inputproto.eis.get_mut(r) {
                c.capture = None;
            }
            self.eis_disconnect(r);
        }
        self.inputproto.capture.captures.retain(|c| c.id != cap);
    }

    pub fn capture_clear_barriers(&mut self, cap: CaptureId) {
        if let Some(c) = self.inputproto.capture.get_mut(cap) {
            c.barriers.clear();
        }
        self.capture_disable(cap);
    }

    pub fn capture_disable(&mut self, cap: CaptureId) {
        self.capture_release(cap, None, None);
        if let Some(c) = self.inputproto.capture.get_mut(cap) {
            c.enabled = false;
        }
    }

    /// Runs before the motion moves the pointer by `step`; an active capture gets `delta`, which no
    /// magnifier divided. True when it went to the receiver or just activated a capture.
    pub fn capture_motion(
        &mut self,
        delta: Point<f64, Logical>,
        step: Point<f64, Logical>,
    ) -> bool {
        if let Some(a) = self.inputproto.capture.active.as_ref() {
            if let Some(d) = self.capture_devices(a.capture)
                && let Some(dev) = &d.pointer
                && let Some(p) = dev.interface::<reis::eis::Pointer>()
            {
                p.motion_relative(delta.x as f32, delta.y as f32);
            }
            self.capture_frame();
            return true;
        }
        // A capture started under the lock would keep every click from the lock screen.
        if self.console_holds_input() || !self.inputproto.capture.captures.iter().any(|c| c.enabled)
        {
            return false;
        }
        // Before `from`: it can put the pointer where a lock that ended wants it.
        self.refresh_constraint();
        let from = self.pointer_location();
        let Some(to) = self.constrain(&self.pointer(), step) else {
            return false;
        };
        let (from, to) = ((from.x, from.y), (to.x, to.y));
        let st = &self.inputproto.capture;
        let hit = st
            .captures
            .iter()
            // Activating for a receiver with no pointer device would hide the cursor with no way
            // back.
            .filter(|c| {
                c.enabled && self.capture_devices(c.id).is_some_and(|d| d.pointer.is_some())
            })
            .find_map(|c| {
                (c.barriers.iter()).find_map(|b| crossing(from, to, b).map(|at| (c.id, b.id, at)))
            });
        let Some((cap, barrier, clamp)) = hit else {
            return false;
        };
        self.pointer_to(clamp.into(), InputTime::now());
        self.capture_activate(cap, barrier, to);
        true
    }

    /// The hidden pointer goes to `pos` without telling a client. False when nothing is captured.
    pub fn capture_absolute(&mut self, pos: Point<f64, Logical>) -> bool {
        if !self.inputproto.captured() {
            return false;
        }
        let pointer = self.pointer();
        pointer.set_location(pos);
        true
    }

    fn capture_activate(&mut self, cap: CaptureId, barrier_id: u32, target: (f64, f64)) {
        // A drag would take the button releases below as its drop.
        self.cancel_drag();
        self.vk_release_held();
        // Before `active` is set: after it the releases would go to the receiver, and the clients
        // would keep the keys and buttons down.
        let time = InputTime::now();
        let kb = self.keyboard();
        for k in kb.pressed_keys() {
            let serial = SERIAL_COUNTER.next_serial();
            kb.input_forward(self, k, KeyState::Released, serial, time, false);
        }
        for b in std::mem::take(&mut self.inputproto.capture.local_buttons) {
            self.handle_button(b, ButtonState::Released, time);
        }
        // What the way to the border left owed would come back to a window here.
        self.settle_pointer();
        self.clear_pointer_focus();
        self.tools_leave(time);
        let st = &mut self.inputproto.capture;
        // Step by 16 and skip 0, which a release request reads as "whatever is active".
        st.next_activation = st.next_activation.wrapping_add(16).max(1);
        let id = st.next_activation;
        st.active = Some(Active { capture: cap, activation_id: id });
        if let Some(c) = st.get_mut(cap) {
            c.resource.activated(id, barrier_id, target.0, target.1);
            c.stall = Stall::default();
        }
        self.cursor = CursorImageStatus::Hidden;
        self.redraw_all();
        if let Some(d) = self.capture_devices(cap) {
            for dev in d.iter() {
                dev.start_emulating(id);
            }
            self.capture_flush(cap);
        }
        log::info!("input capture {id} activated on barrier {barrier_id}");
    }

    /// No effect unless `cap` is active and `activation_id` is its current one or None. With `pos`
    /// the pointer goes there first.
    pub fn capture_release(
        &mut self,
        cap: CaptureId,
        activation_id: Option<u32>,
        pos: Option<(f64, f64)>,
    ) {
        let st = &self.inputproto.capture;
        let active = st.active.as_ref().map(|a| (a.capture, a.activation_id));
        let Some((_, id)) = active.filter(|&now| release_applies(now, cap, activation_id)) else {
            return;
        };
        // A key left down on the receiver would stay down after the capture ends.
        let (keys, buttons) = match self.inputproto.capture.get_mut(cap) {
            Some(c) => {
                (std::mem::take(&mut c.forwarded_keys), std::mem::take(&mut c.forwarded_buttons))
            }
            None => Default::default(),
        };
        let time_us = self.monotonic_us();
        if let Some(d) = self.capture_devices(cap) {
            release_forwarded(d, keys, buttons, time_us);
            for dev in d.iter() {
                dev.stop_emulating();
            }
            self.capture_flush(cap);
        }
        self.inputproto.capture.active = None;
        // No window heard of a modifier pressed or let go of meanwhile.
        self.keyboard().advertise_modifier_state(self);
        let at = pos.map_or_else(|| self.pointer_location(), Point::from);
        self.set_cursor("default");
        self.pointer_led_to(at, InputTime::now());
        if let Some(c) = self.inputproto.capture.get(cap) {
            c.resource.deactivated(id);
        }
        log::info!("input capture {id} released");
    }

    fn capture_flush(&mut self, cap: CaptureId) {
        if let Some(r) = self.inputproto.capture.get(cap).and_then(|c| c.receiver) {
            self.eis_flush(r);
        }
    }

    pub fn capture_receiver_gone(&mut self, cap: CaptureId) {
        self.capture_release(cap, None, None);
        if let Some(c) = self.inputproto.capture.get_mut(cap) {
            c.receiver = None;
            // The devices went with the client; nothing is left to release on.
            c.forwarded_keys.clear();
            c.forwarded_buttons.clear();
        }
    }

    pub fn capture_devices_replaced(&mut self, cap: CaptureId) {
        let Some(id) = (self.inputproto.capture.active.as_ref())
            .filter(|a| a.capture == cap)
            .map(|a| a.activation_id)
        else {
            return;
        };
        // The new devices never saw the presses, so they must not get the releases.
        if let Some(c) = self.inputproto.capture.get_mut(cap) {
            c.forwarded_keys.clear();
            c.forwarded_buttons.clear();
        }
        if let Some(d) = self.capture_devices(cap) {
            for dev in d.iter() {
                dev.start_emulating(id);
            }
        }
    }

    pub fn capture_layout_changed(&mut self) {
        let caps: Vec<CaptureId> = (self.inputproto.capture.captures.iter())
            .filter(|c| !c.barriers.is_empty() || c.enabled)
            .map(|c| c.id)
            .collect();
        for cap in caps {
            self.capture_clear_barriers(cap);
            if let Some(c) = self.inputproto.capture.get(cap) {
                c.resource.zones_changed();
            }
        }
    }

    pub fn input_layout_changed(&mut self) {
        self.eis_readvertise();
        self.capture_layout_changed();
    }

    pub fn release_capture(&mut self) {
        if let Some(cap) = self.inputproto.capture.active.as_ref().map(|a| a.capture) {
            self.capture_release(cap, None, None);
        }
    }

    /// True when it went to the receiver. Buttons this desktop keeps are counted so an activation
    /// can release them.
    pub fn capture_button(&mut self, button: u32, state: ButtonState) -> bool {
        let pressed = state == ButtonState::Pressed;
        if !self.inputproto.gated() {
            hold(&mut self.inputproto.capture.local_buttons, button, pressed);
            return false;
        }
        let Some(cap) = self.inputproto.capture.active.as_ref().map(|a| a.capture) else {
            return true;
        };
        let has_button = self
            .capture_devices(cap)
            .and_then(|d| d.pointer.as_ref())
            .and_then(|dev| dev.interface::<reis::eis::Button>());
        if let Some(b) = has_button {
            let s = if pressed {
                reis::eis::button::ButtonState::Press
            } else {
                reis::eis::button::ButtonState::Released
            };
            b.button(button, s);
            if let Some(c) = self.inputproto.capture.get_mut(cap) {
                hold(&mut c.forwarded_buttons, button, pressed);
            }
        }
        self.capture_frame();
        true
    }

    pub fn capture_axis(&mut self, frame: &AxisFrame) -> bool {
        if !self.inputproto.gated() {
            return false;
        }
        if let Some(cap) = self.inputproto.capture.active.as_ref().map(|a| a.capture)
            && let Some(dev) = self.capture_devices(cap).and_then(|d| d.pointer.as_ref())
            && let Some(s) = dev.interface::<reis::eis::Scroll>()
        {
            let (dx, dy) = frame.axis;
            let (nx, ny) = frame.v120.unwrap_or((0, 0));
            if nx != 0 {
                s.scroll_discrete(nx, 0);
            } else if dx != 0.0 {
                s.scroll(dx as f32, 0.0);
            }
            if ny != 0 {
                s.scroll_discrete(0, ny);
            } else if dy != 0.0 {
                s.scroll(0.0, dy as f32);
            }
        }
        self.capture_frame();
        true
    }

    pub fn capture_key(&mut self, keycode: u32, pressed: bool) {
        let Some(cap) = self.inputproto.capture.active.as_ref().map(|a| a.capture) else {
            return;
        };
        let time_us = self.monotonic_us();
        let Some(dev) = self.capture_devices(cap).and_then(|d| d.keyboard.as_ref()) else {
            return;
        };
        let Some(k) = dev.interface::<reis::eis::Keyboard>() else {
            return;
        };
        let s = if pressed {
            reis::eis::keyboard::KeyState::Press
        } else {
            reis::eis::keyboard::KeyState::Released
        };
        k.key(keycode, s);
        dev.frame(time_us);
        if let Some(c) = self.inputproto.capture.get_mut(cap) {
            hold(&mut c.forwarded_keys, keycode, pressed);
        }
        self.capture_flush_active();
    }

    fn capture_frame(&mut self) {
        let Some(cap) = self.inputproto.capture.active.as_ref().map(|a| a.capture) else {
            return;
        };
        let time_us = self.monotonic_us();
        if let Some(dev) = self.capture_devices(cap).and_then(|d| d.pointer.as_ref()) {
            dev.frame(time_us);
        }
        self.capture_flush_active();
    }

    fn capture_flush_active(&mut self) {
        let Some(cap) = self.inputproto.capture.active.as_ref().map(|a| a.capture) else {
            return;
        };
        let Some(receiver) = self.inputproto.capture.get(cap).and_then(|c| c.receiver) else {
            return;
        };
        let drained = self.eis_flush(receiver);
        let stalled = (self.inputproto.capture.get_mut(cap))
            .is_some_and(|c| c.stall.record(drained, Instant::now()));
        if stalled {
            log::warn!("input capture: receiver stopped reading, taking input back");
            self.eis_disconnect(receiver);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consent::answering::Portal;
    use crate::harness::input_client::reprise_input_capture_v1::RepriseInputCaptureV1;
    use crate::harness::{EiPeer, Harness, TestClient, Toplevel};
    use crate::inputproto::{DEVICE_POINTER, InputSource};
    use crate::magnifier::ZoomStep;

    /// Another computer on the right of an 800 pixel screen, and the portal that asked for it.
    fn neighbour(h: &mut Harness) -> (Portal, RepriseInputCaptureV1, EiPeer) {
        let mut portal = Portal::new(h);
        let capture = portal.input.create_capture(&portal.c.qh(), ());
        capture.add_barrier(1, 800, 0, 800, 599);
        capture.enable();
        h.roundtrip(&mut portal.c);
        let id = h.state.inputproto.capture.captures[0].id;
        let receiver = crate::eis::Kind::Receiver;
        let peer = h.ei_peer(receiver, false, Some(id), DEVICE_POINTER, "");
        h.state.inputproto.capture.captures[0].receiver = Some(peer.id);
        (portal, capture, peer)
    }

    /// Over the border to [`neighbour`]'s computer.
    fn cross(h: &mut Harness) {
        h.pointer_to(790.0, 100.0);
        let step = (20.0, 0.0);
        assert!(h.from(InputSource::Physical, |s| s.capture_motion(step.into(), step.into())));
    }

    #[test]
    fn a_click_right_after_a_capture_put_the_pointer_on_a_prompt_answers_nothing() {
        use crate::harness::{LEFT, clock::advance};
        use reprisekit::controls::form::CONSENT_ARM;
        let mut h = Harness::new();
        let ((mut p, prompt), _app) = crate::consent::tests::prompt_and_window(&mut h);
        let on = crate::consent::tests::middle(&h, &prompt);
        let (mut portal, capture, _peer) = neighbour(&mut h);
        cross(&mut h);
        advance(CONSENT_ARM);
        capture.release(0, 1, on.x, on.y);
        h.roundtrip(&mut portal.c);
        assert_eq!(h.state.pointer_location(), on);
        for heard in [0, 2] {
            h.button(LEFT, true);
            h.button(LEFT, false);
            h.roundtrip(&mut p);
            assert_eq!(p.side.buttons.len(), heard);
            advance(CONSENT_ARM * 2);
        }
    }

    #[test]
    fn a_push_goes_over_the_border_unless_a_program_holds_the_pointer_or_the_zoom_stops_it_short() {
        type Hold = fn(&mut Harness, &mut TestClient, Toplevel);
        let cases: [(&str, f64, Hold, bool); 4] = [
            ("free", 799.0, |_, _, _| {}, true),
            ("confined", 799.0, |h, c, t| h.confine_pointer(c, t), false),
            ("locked", 799.0, |h, c, t| drop(h.lock_pointer(c, t, false, (1.0, 1.0))), false),
            ("10 at 2x", 792.0, |h, _, _| h.state.zoom(ZoomStep::Toggle), false),
        ];
        for (what, x, hold, over) in cases {
            let mut h = Harness::new();
            h.output("TEST-1", 800, 600);
            let (mut c, t) = h.client("test.app", 300, 200);
            // Its surface ends at the screen's right edge.
            h.state.move_to(t.id, 0, 100);
            let frame = h.state.win(t.id).unwrap().surface_origin().0;
            h.state.move_to(t.id, 500 - frame, 100);
            let _kept = neighbour(&mut h);
            h.pointer_to(x, 200.0);
            hold(&mut h, &mut c, t);
            h.from(InputSource::Physical, |s| {
                s.device_moved_by((10.0, 0.0).into(), (10.0, 0.0).into(), InputTime::now())
            });
            assert_eq!(h.state.inputproto.captured(), over, "{what}");
        }
    }

    #[test]
    fn the_keypad_goes_over_the_border_and_then_moves_nothing_here_nor_does_a_pen() {
        const KP_4: u32 = 75;
        const KP_6: u32 = 77;
        let mut config = crate::config::Config::default();
        config.accessibility.mouse_keys = true;
        config.accessibility.mouse_keys_num_lock = false;
        let mut h = Harness::with_config(config);
        h.output("TEST-1", 800, 600);
        h.state.mousekeys_configured();
        let (_c, t) = h.client("test.app", 300, 200);
        h.state.move_to(t.id, 600, 100);
        let _kept = neighbour(&mut h);
        h.pointer_to(799.0, 200.0);
        let on_window = |h: &Harness| h.state.pointers.focus.is_some();
        let tap = |h: &mut Harness, code| {
            h.tap_key(code);
            h.run_for(50);
        };
        assert!(on_window(&h));
        tap(&mut h, KP_6);
        assert!(h.state.inputproto.captured());
        assert!(!on_window(&h), "over the border");
        tap(&mut h, KP_4);
        assert!(!on_window(&h), "the keypad");
        crate::tablet::tests::pen_to(&mut h, (700.0, 200.0));
        assert!(!on_window(&h), "a pen");
    }

    #[test]
    fn a_held_key_ends_at_the_border_and_the_modifiers_count_as_they_are_on_the_way_back() {
        use crate::harness::keys::{KEY_A, KEY_LEFTCTRL};
        // Ctrl goes down before the border and up behind it, or down behind it and stays.
        for (before, ime) in [(true, false), (false, false), (true, true)] {
            let case = format!("before: {before}, input method: {ime}");
            let mut h = Harness::new();
            h.output("TEST-1", 800, 600);
            let (mut c, _) = h.client("test.app", 300, 200);
            let mut m = if ime { h.answering_input_method() } else { h.connect() };
            let (mut portal, capture, _peer) = neighbour(&mut h);
            if before {
                h.key(KEY_LEFTCTRL, true);
                h.roundtrip(&mut m);
            }
            cross(&mut h);
            h.roundtrip(&mut m);
            h.roundtrip(&mut c);
            let ended = [(KEY_LEFTCTRL, true), (KEY_LEFTCTRL, false)];
            let heard = if before { &ended[..] } else { &[] };
            assert_eq!(c.keys_heard(), heard, "{case}");
            h.key(KEY_LEFTCTRL, !before);
            h.roundtrip(&mut m);
            capture.release(0, 1, 100.0, 100.0);
            h.roundtrip(&mut portal.c);
            h.tap_key(KEY_A);
            h.roundtrip(&mut m);
            h.roundtrip(&mut c);
            let mods = if before { 0 } else { 4 };
            assert_eq!(c.presses_read().last(), Some(&(KEY_A, mods)), "{case}");
        }
    }

    #[test]
    fn a_capture_carries_at_most_max_barriers() {
        let mut barriers = Vec::new();
        for i in 0..BARRIERS as u32 {
            let b = vertical(i as i32 * 10, 0, 100);
            assert_eq!(add_barrier(&mut barriers, Barrier { id: i, ..b }), Added::Ok);
        }
        assert_eq!(barriers.len(), BARRIERS);
        let more = vertical(5000, 0, 100);
        assert_eq!(add_barrier(&mut barriers, more), Added::TooMany);
        let bad = Barrier { id: 1, x1: 0, y1: 0, x2: 10, y2: 10 };
        assert_eq!(add_barrier(&mut barriers, bad), Added::Invalid);
        assert_eq!(barriers.len(), BARRIERS, "neither was kept");
    }

    #[test]
    fn a_forwarded_press_is_held_once_until_its_release() {
        let mut held = Vec::new();
        hold(&mut held, 30, true);
        hold(&mut held, 30, true);
        hold(&mut held, 31, true);
        assert_eq!(held, [30, 31]);
        hold(&mut held, 30, false);
        assert_eq!(held, [31]);
    }

    fn vertical(x: i32, y1: i32, y2: i32) -> Barrier {
        Barrier { id: 1, x1: x, y1, x2: x, y2 }
    }
    fn horizontal(y: i32, x1: i32, x2: i32) -> Barrier {
        Barrier { id: 2, x1, y1: y, x2, y2: y }
    }

    #[test]
    fn a_move_across_a_barrier_clamps_on_it() {
        let right = vertical(1920, 0, 1079);
        let upper_right = vertical(1920, 0, 539);
        let left = vertical(0, 0, 1079);
        let top = horizontal(0, 0, 1919);
        let bottom = horizontal(1080, 0, 1919);
        for (what, barrier, from, to, want) in [
            ("right", right, (1910.0, 500.0), (1930.0, 500.0), Some((1919.0, 500.0))),
            ("diagonal", right, (1910.0, 100.0), (1930.0, 140.0), Some((1919.0, 120.0))),
            ("staying inside", right, (1900.0, 500.0), (1919.0, 500.0), None),
            ("staying outside", right, (1930.0, 500.0), (1940.0, 500.0), None),
            ("past its end", upper_right, (1910.0, 800.0), (1930.0, 800.0), None),
            ("up", top, (100.0, 5.0), (100.0, -10.0), Some((100.0, 0.0))),
            ("up, staying inside", top, (100.0, 5.0), (100.0, 2.0), None),
            ("down", bottom, (100.0, 1075.0), (100.0, 1090.0), Some((100.0, 1079.0))),
            ("left", left, (3.0, 50.0), (-4.0, 50.0), Some((0.0, 50.0))),
        ] {
            assert_eq!(crossing(from, to, &barrier), want, "{what}");
        }
    }

    #[test]
    fn a_diagonal_is_rejected_and_a_single_pixel_is_not() {
        assert!(!Barrier { id: 3, x1: 0, y1: 0, x2: 10, y2: 10 }.is_valid());
        assert!(vertical(0, 0, 0).is_valid());
    }

    #[test]
    fn a_receiver_stalls_after_three_seconds_of_failed_flushes() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut stall = Stall::default();
        assert!(!stall.record(false, t0));
        assert!(!stall.record(false, t0 + Duration::from_millis(2999)));
        assert!(stall.record(false, t0 + s(3)));
        assert!(!stall.record(true, t0 + s(4)));
        assert!(!stall.record(false, t0 + s(5)));
        assert!(!stall.record(false, t0 + s(7)));
        assert!(stall.record(false, t0 + s(8)));
    }

    #[test]
    fn only_a_release_of_this_capture_with_its_activation_id_or_none_applies() {
        for (what, capture, id, applies) in [
            ("a stale id", 1, Some(16), false),
            ("its id", 1, Some(32), true),
            ("no id forces it", 1, None, true),
            ("another capture", 2, None, false),
            ("another capture's, with this id", 2, Some(32), false),
        ] {
            let got = release_applies((CaptureId(1), 32), CaptureId(capture), id);
            assert_eq!(got, applies, "{what}");
        }
    }
}
