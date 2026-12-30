//! Drawing tablets through tablet-v2. A tool over a surface whose client bound tablet-v2 sends it
//! tablet events; elsewhere, and while Reprise has the pointer (a move, a menu), it drives the
//! pointer. No client gets the tool under the lock, Reprise's own panels or an input capture. Pads
//! are `tabletpad`'s.

use smithay::{
    backend::input::{
        AbsolutePositionEvent, ButtonState, Device, Event, InputBackend, InputTime, ProximityState,
        TabletToolButtonEvent, TabletToolDescriptor, TabletToolEvent, TabletToolProximityEvent,
        TabletToolTipEvent, TabletToolTipState,
    },
    input::{
        pointer::{CursorImageStatus, MotionEvent as PointerMotion},
        tablet::{
            TabletDescriptor, TabletSeatHandler, TabletSeatTrait,
            tool::{
                AxisFrame, ButtonEvent, DownEvent, MotionEvent, ProximityInEvent,
                ProximityOutEvent, TabletToolHandle, UpEvent,
            },
        },
    },
    reexports::wayland_server::{Client, DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Serial, Size, Transform},
    wayland::tablet_manager::TabletManagerState,
};

use crate::{
    compositor::State,
    input::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Hit},
};

/// A tool tip's evdev code, which the consent gate holds a refused tip under.
const BTN_TOUCH: u32 = 0x14a;
const BTN_STYLUS: u32 = 0x14b;
const BTN_STYLUS2: u32 = 0x14c;
#[cfg(test)]
const BTN_STYLUS3: u32 = 0x149;

pub struct TabletState {
    #[allow(dead_code)]
    manager: TabletManagerState,
    tools: Vec<Tool>,
    /// By device id: the active area in mm, from udev's `ID_INPUT_WIDTH_MM` and `_HEIGHT_MM`.
    sizes: Vec<(String, Option<(f64, f64)>)>,
}

impl TabletState {
    /// A tool is over a client that hears it, or holds a pointer button.
    pub fn holds_pointer(&self) -> bool {
        (self.tools.iter()).any(|t| t.focused.is_some() || !t.emulated.is_empty())
    }

    pub fn new(dh: &DisplayHandle) -> TabletState {
        TabletState {
            manager: TabletManagerState::new::<State>(dh),
            tools: Vec::new(),
            sizes: Vec::new(),
        }
    }
}

/// `configured` as `touch::target_output` finds it, else the only output. None spans the layout.
fn tablet_output<'a>(configured: Option<&str>, outputs: &[&'a str]) -> Option<&'a str> {
    match (configured, outputs) {
        (Some(_), _) => crate::touch::target_output(&[configured], outputs),
        (None, [only]) => Some(*only),
        (None, _) => None,
    }
}

/// Centred in `area`. `transform` is the output's, which turns the tablet's native axes too.
fn letterbox(
    area: Rectangle<i32, Logical>,
    transform: Transform,
    size: (f64, f64),
) -> Rectangle<i32, Logical> {
    let shape = transform.transform_size(Size::<f64, Logical>::from(size));
    if !(shape.w > 0.0 && shape.h > 0.0) {
        return area;
    }
    let a = area.size.to_f64();
    let k = (a.w / shape.w).min(a.h / shape.h);
    let (w, h) = (shape.w * k, shape.h * k);
    let x = f64::from(area.loc.x) + (a.w - w) / 2.0;
    let y = f64::from(area.loc.y) + (a.h - h) / 2.0;
    Rectangle::new(
        (x.round() as i32, y.round() as i32).into(),
        (w.round() as i32, h.round() as i32).into(),
    )
}

struct Tool {
    handle: TabletToolHandle<State>,
    focused: Option<WlSurface>,
    /// Pointer buttons this tool pressed; their releases go to the pointer whatever it is over.
    emulated: Vec<u32>,
}

/// Who hears a press of a tool.
enum Pressed {
    /// The program of the surface the tool is on.
    Client,
    /// What the pointer is on, as a button of its own.
    Pointer,
    Nobody,
}

pub fn emulated_button(button: u32) -> Option<u32> {
    match button {
        BTN_STYLUS => Some(BTN_RIGHT),
        BTN_STYLUS2 => Some(BTN_MIDDLE),
        _ => None,
    }
}

impl TabletSeatHandler for State {
    type ToolFocus = WlSurface;

    /// As `cursor_image` does for the pointer.
    fn tablet_tool_image(&mut self, _tool: &TabletToolDescriptor, image: CursorImageStatus) {
        crate::xwayland::hold_cursor_scale(&image);
        self.cursor = image;
        self.redraw_cursor();
    }
}

impl State {
    fn tool(&self, desc: &TabletToolDescriptor) -> Option<&Tool> {
        self.devices.tablet.tools.iter().find(|t| t.handle.descriptor() == desc)
    }

    fn tool_mut(&mut self, desc: &TabletToolDescriptor) -> Option<&mut Tool> {
        self.devices.tablet.tools.iter_mut().find(|t| t.handle.descriptor() == desc)
    }

    fn tool_handle(&mut self, desc: &TabletToolDescriptor) -> TabletToolHandle<State> {
        if let Some(t) = self.tool(desc) {
            return t.handle.clone();
        }
        let dh = self.dh.clone();
        let handle = self.seat.tablet_seat().add_wp_tool(self, &dh, desc);
        self.devices.tablet.tools.push(Tool {
            handle: handle.clone(),
            focused: None,
            emulated: Vec::new(),
        });
        handle
    }

    /// Its size serves `keep_aspect`.
    pub fn tablet_added(&mut self, device: &impl Device) {
        let size = crate::touch::size_mm(device);
        let id = device.id();
        let sizes = &mut self.devices.tablet.sizes;
        sizes.retain(|(d, _)| *d != id);
        sizes.push((id, size));
    }

    /// With none left, every tool goes too.
    pub fn tablet_removed(&mut self, device: &impl Device, desc: &TabletDescriptor) {
        let id = device.id();
        self.devices.tablet.sizes.retain(|(d, _)| *d != id);
        let tablets = self.seat.tablet_seat();
        tablets.remove_tablet(desc);
        if tablets.count_tablets() > 0 {
            return;
        }
        let descs: Vec<TabletToolDescriptor> =
            self.devices.tablet.tools.iter().map(|t| t.handle.descriptor().clone()).collect();
        for d in &descs {
            self.release_emulated(d, InputTime::now());
        }
        tablets.clear_tools();
        self.devices.tablet.tools.clear();
    }

    /// As for touch, and not under an input capture.
    pub(crate) fn clients_may_have_tool(&self) -> bool {
        self.clients_may_have_touch() && !self.inputproto.gated()
    }

    /// The layout point for the event's 0..1 position: on its mapped output (`tablet_output`),
    /// turned with it, letterboxed with `keep_aspect`, and under a zoom at what the zoom shows.
    fn tool_point<B: InputBackend>(
        &self,
        ev: &impl AbsolutePositionEvent<B>,
    ) -> Point<f64, Logical> {
        let device = ev.device();
        let entry = crate::config::find_tablet(&self.config.tablets, &device.name());
        let outputs: Vec<(String, Transform, Rectangle<i32, Logical>)> = self
            .scene
            .outputs()
            .iter()
            .map(|o| (o.name(), o.current_transform(), reprisescene::output_rect(o)))
            .collect();
        let names: Vec<&str> = outputs.iter().map(|(n, ..)| n.as_str()).collect();
        let (transform, mut area) = tablet_output(entry.and_then(|e| e.output.as_deref()), &names)
            .and_then(|t| outputs.iter().find(|(n, ..)| n == t))
            .map_or_else(|| (Transform::Normal, self.absolute_area()), |(_, t, r)| (*t, *r));
        if entry.is_some_and(|e| e.keep_aspect) {
            let id = device.id();
            let sizes = &self.devices.tablet.sizes;
            if let Some(size) = sizes.iter().find(|(d, _)| *d == id).and_then(|(_, s)| *s) {
                area = letterbox(area, transform, size);
            }
        }
        let norm = ev.position_transformed((1, 1).into());
        self.zoom_absolute(crate::touch::place(transform, (norm.x, norm.y), area))
    }

    fn accepts_tool(&self, tool: &TabletToolHandle<State>, surface: &WlSurface) -> bool {
        self.dh.get_client(surface.id()).is_ok_and(|c| tool.client_tools(&c).next().is_some())
    }

    /// Without a pointer focus, as the tool's client gets tablet events instead.
    fn cursor_to(&mut self, pos: Point<f64, Logical>, time: InputTime) {
        let pointer = self.pointer();
        pointer.motion(
            self,
            None,
            &PointerMotion { location: pos, serial: SERIAL_COUNTER.next_serial(), time },
        );
        pointer.frame(self);
        crate::autohideview::poke(self);
        self.redraw_pointer();
    }

    /// To the surface under it when its client takes tablet events or holds the tip's grab, else to
    /// the pointer.
    fn tool_moved(
        &mut self,
        desc: &TabletToolDescriptor,
        pos: Point<f64, Logical>,
        time: InputTime,
    ) {
        if self.capture_absolute(pos) {
            return;
        }
        let Some(tool) = self.tool(desc) else {
            return;
        };
        let handle = tool.handle.clone();
        let emulating = !tool.emulated.is_empty();
        let focused = tool.focused.clone();
        let motion = MotionEvent { location: pos, serial: SERIAL_COUNTER.next_serial(), time };
        if !emulating && self.clients_may_have_tool() {
            if handle.is_grabbed() && focused.is_some() {
                self.cursor_to(pos, time);
                handle.motion(self, None, &motion);
                return;
            }
            if let Hit::Surface { surface, origin, .. } = self.scene_hit(pos)
                && self.accepts_tool(&handle, &surface)
            {
                // A new surface starts from the arrow until its client sets a cursor.
                if focused.as_ref() != Some(&surface) {
                    self.set_cursor("default");
                }
                if let Some(t) = self.tool_mut(desc) {
                    t.focused = Some(surface.clone());
                }
                self.cursor_to(pos, time);
                handle.motion(self, Some((surface, origin)), &motion);
                return;
            }
        }
        self.tool_leave(desc, pos, time);
        self.pointer_to(pos, time);
    }

    fn tool_leave(
        &mut self,
        desc: &TabletToolDescriptor,
        pos: Point<f64, Logical>,
        time: InputTime,
    ) {
        let Some(tool) = self.tool_mut(desc) else {
            return;
        };
        if tool.focused.take().is_none() {
            return;
        }
        let handle = tool.handle.clone();
        let serial = SERIAL_COUNTER.next_serial();
        if handle.is_grabbed() {
            handle.unset_grab(self, serial, time);
        }
        handle.motion(self, None, &MotionEvent { location: pos, serial, time });
        self.set_cursor("default");
    }

    pub(crate) fn tools_leave(&mut self, time: InputTime) {
        let pos = self.pointer_location();
        let on: Vec<TabletToolDescriptor> = (self.devices.tablet.tools.iter())
            .filter(|t| t.focused.is_some())
            .map(|t| t.handle.descriptor().clone())
            .collect();
        for desc in on {
            self.tool_leave(&desc, pos, time);
            self.tool_handle(&desc).frame(self, time);
        }
    }

    pub fn tool_proximity<B: InputBackend>(&mut self, ev: &B::TabletToolProximityEvent) {
        let desc = ev.tool();
        let time = Event::time(ev);
        let pos = self.tool_point(ev);
        let handle = self.tool_handle(&desc);
        match ev.state() {
            ProximityState::In => {
                let tablets = self.seat.tablet_seat();
                let id = TabletDescriptor::from(&ev.device());
                let tablet = tablets.get_tablet(&id).unwrap_or_else(|| {
                    let dh = self.dh.clone();
                    tablets.add_wp_tablet(&dh, &id)
                });
                // In proximity first, on no surface; the motion then finds where it goes.
                handle.proximity_in(
                    self,
                    None,
                    tablet,
                    &ProximityInEvent {
                        location: pos,
                        axis: None,
                        serial: SERIAL_COUNTER.next_serial(),
                        time,
                    },
                );
                self.tool_moved(&desc, pos, time);
            }
            ProximityState::Out => {
                self.release_emulated(&desc, time);
                handle.proximity_out(
                    self,
                    &ProximityOutEvent { serial: SERIAL_COUNTER.next_serial(), time },
                );
                if let Some(t) = self.tool_mut(&desc)
                    && t.focused.take().is_some()
                {
                    self.set_cursor("default");
                }
            }
        }
        handle.frame(self, time);
    }

    pub fn tool_axis<B: InputBackend>(&mut self, ev: &B::TabletToolAxisEvent) {
        let desc = ev.tool();
        let time = Event::time(ev);
        let handle = self.tool_handle(&desc);
        // Only a move of the tool moves the cursor.
        if ev.delta() != Point::default() {
            let pos = self.tool_point(ev);
            self.tool_moved(&desc, pos, time);
        }
        if self.tool(&desc).is_some_and(|t| t.focused.is_some()) {
            handle.axis(
                self,
                AxisFrame {
                    pressure: ev.pressure_has_changed().then(|| ev.pressure()),
                    distance: ev.distance_has_changed().then(|| ev.distance()),
                    tilt: ev.tilt_has_changed().then(|| ev.tilt()),
                    rotation: ev.rotation_has_changed().then(|| ev.rotation()),
                    slider: ev.slider_has_changed().then(|| ev.slider_position()),
                    wheel: ev
                        .wheel_has_changed()
                        .then(|| (ev.wheel_delta(), ev.wheel_delta_discrete())),
                },
            );
        }
        handle.frame(self, time);
    }

    /// On a tablet-v2 surface the tip focuses like a click and holds the surface until it comes up;
    /// elsewhere it is the left button.
    pub fn tool_tip<B: InputBackend>(&mut self, ev: &B::TabletToolTipEvent) {
        let desc = ev.tool();
        let time = Event::time(ev);
        let down = ev.tip_state() == TabletToolTipState::Down;
        if crate::wake::swallows(self, crate::wake::Press::Tool(BTN_TOUCH), down) {
            return;
        }
        let handle = self.tool_handle(&desc);
        self.tip(&desc, &handle, down, time);
        handle.frame(self, time);
    }

    fn tip(
        &mut self,
        desc: &TabletToolDescriptor,
        handle: &TabletToolHandle<State>,
        down: bool,
        time: InputTime,
    ) {
        if !down && self.tool(desc).is_some_and(|t| t.emulated.contains(&BTN_LEFT)) {
            self.emulate(desc, BTN_LEFT, false, time);
            return;
        }
        let pos = self.pointer_location();
        // A refused tip's up stays away with it, wherever the tool went since.
        if !down && self.consent_refuses_button(BTN_TOUCH, false, pos) {
            return;
        }
        if down {
            match self.tool_press(desc, BTN_TOUCH, pos, time) {
                Pressed::Client => {
                    let serial = SERIAL_COUNTER.next_serial();
                    // Smithay holds the surface (its down grab) until the tip is up.
                    handle.down(self, &DownEvent { serial, time });
                    self.tool_heard(desc, serial);
                }
                Pressed::Pointer => self.emulate(desc, BTN_LEFT, true, time),
                Pressed::Nobody => {}
            }
        } else if self.tool(desc).is_some_and(|t| t.focused.is_some()) {
            handle.up(self, &UpEvent { serial: SERIAL_COUNTER.next_serial(), time });
        }
    }

    /// Who hears a press of `button`, the tip's or a side button's. The window under the tool has
    /// the focus then, as after a click.
    fn tool_press(
        &mut self,
        desc: &TabletToolDescriptor,
        button: u32,
        pos: Point<f64, Logical>,
        time: InputTime,
    ) -> Pressed {
        // A tool still on a surface from before a menu opened leaves it first.
        if !self.clients_may_have_tool() {
            self.tool_leave(desc, pos, time);
        }
        let Some(tool) = self.tool(desc).filter(|t| t.focused.is_some()) else {
            return Pressed::Pointer;
        };
        // A stroke that left its window keeps it for the side buttons too.
        let held = tool.handle.is_grabbed();
        self.tool_pressed(desc);
        if self.consent_refuses_button(button, true, pos) {
            return Pressed::Nobody;
        }
        if !held
            && let Hit::Surface { window, surface, .. } = self.scene_hit(pos)
            && !self.focus_for_press(&surface, window)
        {
            return Pressed::Nobody;
        }
        Pressed::Client
    }

    /// To the tablet-v2 surface the tool is on, else a pointer button.
    pub fn tool_button<B: InputBackend>(&mut self, ev: &B::TabletToolButtonEvent) {
        let pressed = ev.button_state() == ButtonState::Pressed;
        if crate::wake::swallows(self, crate::wake::Press::Tool(ev.button()), pressed) {
            return;
        }
        self.stylus_button(&ev.tool(), ev.button(), pressed, Event::time(ev));
    }

    fn stylus_button(
        &mut self,
        desc: &TabletToolDescriptor,
        button: u32,
        pressed: bool,
        time: InputTime,
    ) {
        let handle = self.tool_handle(desc);
        let as_pointer = emulated_button(button);
        let Some(tool) = self.tool(desc) else {
            return;
        };
        let (focused, emulated_up) =
            (tool.focused.is_some(), as_pointer.filter(|b| !pressed && tool.emulated.contains(b)));
        let pos = self.pointer_location();
        if let Some(b) = emulated_up {
            self.emulate(desc, b, false, time);
        } else if !pressed && self.consent_refuses_button(button, false, pos) {
            // A refused press's release stays away with it, wherever the tool went since.
        } else if pressed {
            match self.tool_press(desc, button, pos, time) {
                Pressed::Client => {
                    let serial = SERIAL_COUNTER.next_serial();
                    let state = ButtonState::Pressed;
                    handle.button(self, &ButtonEvent { serial, button, state, time });
                    self.tool_heard(desc, serial);
                }
                Pressed::Pointer => {
                    if let Some(b) = as_pointer {
                        self.emulate(desc, b, true, time);
                    }
                }
                Pressed::Nobody => {}
            }
        } else if focused {
            let (serial, state) = (SERIAL_COUNTER.next_serial(), ButtonState::Released);
            handle.button(self, &ButtonEvent { serial, button, state, time });
        }
        handle.frame(self, time);
    }

    /// A press another client heard is over.
    fn tool_pressed(&mut self, desc: &TabletToolDescriptor) {
        let client = self.tool_client(desc);
        self.last_press.input_to(client.as_ref().map(|c| c.id()).as_ref());
        self.pressed_into(client.as_ref(), self.pointer_location());
    }

    /// The surface the tool is on heard its press on `serial`, as a pointer press is heard.
    fn tool_heard(&mut self, desc: &TabletToolDescriptor, serial: Serial) {
        let client = self.tool_client(desc).map(|c| c.id());
        self.last_press.heard(client, serial);
    }

    fn tool_client(&self, desc: &TabletToolDescriptor) -> Option<Client> {
        (self.tool(desc)).and_then(|t| t.focused.as_ref()).and_then(|s| s.client())
    }

    /// Remembered until its release.
    fn emulate(
        &mut self,
        desc: &TabletToolDescriptor,
        button: u32,
        pressed: bool,
        time: InputTime,
    ) {
        let Some(tool) = self.tool_mut(desc) else {
            return;
        };
        let state = if pressed {
            tool.emulated.push(button);
            ButtonState::Pressed
        } else {
            tool.emulated.retain(|&b| b != button);
            ButtonState::Released
        };
        self.handle_button(button, state, time);
    }

    /// Its ups will not come.
    fn release_emulated(&mut self, desc: &TabletToolDescriptor, time: InputTime) {
        while let Some(&b) = self.tool(desc).and_then(|t| t.emulated.last()) {
            self.emulate(desc, b, false, time);
        }
    }
}

#[cfg(test)]
impl State {
    /// A pen hovers over `surface`, whose client hears it, or over none that does.
    pub(crate) fn put_pen_on(&mut self, surface: Option<WlSurface>) {
        use smithay::backend::input::{TabletToolCapabilities, TabletToolType};
        let desc = TabletToolDescriptor {
            tool_type: TabletToolType::Pen,
            hardware_serial: 1,
            hardware_id_wacom: 0,
            capabilities: TabletToolCapabilities::empty(),
        };
        self.tool_handle(&desc);
        self.tool_mut(&desc).expect("the pen").focused = surface;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use smithay::backend::input::{TabletToolCapabilities, TabletToolType};

    #[test]
    fn a_tablet_maps_to_its_configured_output_else_the_only_one() {
        let outs = ["eDP-1", "DP-2"];
        assert_eq!(tablet_output(Some("DP-2"), &outs), Some("DP-2"));
        assert_eq!(tablet_output(None, &outs), None, "spans the layout");
        assert_eq!(tablet_output(None, &["DP-2"]), Some("DP-2"));
        assert_eq!(tablet_output(Some("HDMI-A-1"), &["DP-1", "DP-2"]), None);
    }

    #[test]
    fn keep_aspect_letterboxes_the_tablet_inside_its_output() {
        let area = Rectangle::new((1920, 0).into(), (1920, 1200).into());
        let wide = (200.0, 100.0);
        assert_eq!(
            letterbox(area, Transform::Normal, wide),
            Rectangle::new((1920, 120).into(), (1920, 960).into()),
            "bands above and below"
        );
        assert_eq!(
            letterbox(area, Transform::_90, wide),
            Rectangle::new((2580, 0).into(), (600, 1200).into()),
            "a turned output stands the tablet up: bands at the sides"
        );
        assert_eq!(
            letterbox(area, Transform::Normal, (192.0, 120.0)),
            area,
            "the output's own shape fills it"
        );
        assert_eq!(letterbox(area, Transform::Normal, (0.0, 100.0)), area);
        let boxed = letterbox(area, Transform::Normal, wide);
        let at = |norm| {
            let p = crate::touch::place(Transform::Normal, norm, boxed);
            (p.x, p.y)
        };
        assert_eq!(at((0.0, 0.0)), (1920.0, 120.0));
        assert_eq!(at((1.0, 1.0)), (3840.0, 1080.0));
    }

    #[test]
    fn a_stylus_tip_on_another_programs_window_ends_a_taps_trust() {
        let mut l = crate::activation::tests::launcher();
        let down = l.tap_panel();
        let desc = TabletToolDescriptor {
            tool_type: TabletToolType::Pen,
            hardware_serial: 1,
            hardware_id_wacom: 0,
            capabilities: TabletToolCapabilities::empty(),
        };
        let handle = l.h.state.tool_handle(&desc);
        let busy = (l.h.state.win(l.busy.1.id)).expect("busy").wl_surface().clone();
        l.h.state.tool_mut(&desc).expect("the pen").focused = Some(busy);
        let (x, y) = l.busy_point();
        l.h.pointer_to(x, y);
        l.h.state.tip(&desc, &handle, true, InputTime::now());
        l.raise_on(down);
        assert!(l.keyboard_on_busy());
    }

    #[test]
    fn a_stylus_tip_on_another_programs_window_is_a_turn() {
        let mut l = crate::activation::tests::launcher();
        let desc = TabletToolDescriptor {
            tool_type: TabletToolType::Pen,
            hardware_serial: 1,
            hardware_id_wacom: 0,
            capabilities: TabletToolCapabilities::empty(),
        };
        let handle = l.h.state.tool_handle(&desc);
        let busy = (l.h.state.win(l.busy.1.id)).expect("busy").wl_surface().clone();
        l.h.state.tool_mut(&desc).expect("the pen").focused = Some(busy);
        let (x, y) = l.busy_point();
        l.h.pointer_to(x, y);
        let before = l.h.state.turns.count();
        l.h.state.tip(&desc, &handle, true, InputTime::now());
        l.h.state.tip(&desc, &handle, false, InputTime::now());
        l.h.state.tip(&desc, &handle, true, InputTime::now());
        assert_eq!(l.h.state.turns.count(), before + 1, "one turn to busy");
    }

    fn pen() -> TabletToolDescriptor {
        TabletToolDescriptor {
            tool_type: TabletToolType::Pen,
            hardware_serial: 1,
            hardware_id_wacom: 0,
            capabilities: TabletToolCapabilities::empty(),
        }
    }

    pub(crate) fn pen_to(h: &mut crate::harness::Harness, at: (f64, f64)) {
        h.state.tool_handle(&pen());
        h.state.tool_moved(&pen(), at.into(), InputTime::now());
    }

    #[test]
    fn a_pen_near_a_second_tablet_moves_to_it() {
        let (done, took) = std::sync::mpsc::channel();
        // On a thread of its own: a lock taken twice there never returns.
        std::thread::spawn(move || {
            let mut h = crate::harness::Harness::new();
            let handle = h.state.tool_handle(&pen());
            let tablets = h.state.seat.tablet_seat();
            let mut last = None;
            for name in ["one", "two"] {
                let id = TabletDescriptor { name: name.into(), usb_id: None, syspath: None };
                let tablet = tablets.add_wp_tablet(&h.state.dh.clone(), &id);
                last = Some(tablet.clone());
                let near = ProximityInEvent {
                    location: (5.0, 5.0).into(),
                    axis: None,
                    serial: SERIAL_COUNTER.next_serial(),
                    time: InputTime::now(),
                };
                handle.proximity_in(&mut h.state, None, tablet, &near);
            }
            done.send(handle.current_tablet() == last).unwrap();
        });
        assert_eq!(took.recv_timeout(crate::harness::CEILING), Ok(true));
    }

    #[test]
    fn a_side_button_goes_past_the_program_under_the_pen_where_the_tip_does() {
        type Opens = fn(&mut crate::harness::Harness);
        let cases: [(&str, Opens, bool, bool); 3] = [
            ("nothing open", |_| {}, true, true),
            ("a menu", |h| h.state.toggle_start_from_keys(), true, false),
            ("the lock", |h| crate::lockview::lock(&mut h.state), false, false),
        ];
        for (what, open, stays, hears) in cases {
            let mut l = crate::activation::tests::launcher();
            let desc = pen();
            l.h.state.tool_handle(&desc);
            l.h.state.focus_window(l.target.id);
            l.h.state.move_to(l.busy.1.id, 600, 400);
            let (x, y) = l.busy_point();
            l.h.pointer_to(x, y);
            assert!(!l.keyboard_on_busy());
            let busy = l.h.state.win(l.busy.1.id).expect("busy").wl_surface().clone();
            l.h.state.tool_mut(&desc).expect("the pen").focused = Some(busy);
            open(&mut l.h);
            let on = |l: &crate::activation::tests::Launcher| {
                l.h.state.tool(&pen()).expect("the pen").focused.is_some()
            };
            assert_eq!(on(&l), stays, "{what}, before the press");
            l.h.state.stylus_button(&desc, BTN_STYLUS3, true, InputTime::now());
            assert_eq!((on(&l), l.keyboard_on_busy()), (hears, hears), "{what}");
        }
    }

    #[test]
    fn a_stylus_button_or_tip_is_a_press_the_program_under_the_pen_heard() {
        use std::time::Instant;
        let mut l = crate::activation::tests::launcher();
        let desc = pen();
        let handle = l.h.state.tool_handle(&desc);
        let busy = (l.h.state.win(l.busy.1.id)).expect("busy").wl_surface().clone();
        let client = busy.client().expect("busy's client").id();
        l.h.state.tool_mut(&desc).expect("the pen").focused = Some(busy);
        let (x, y) = l.busy_point();
        l.h.pointer_to(x, y);
        l.h.state.last_press.end();
        l.h.state.stylus_button(&desc, BTN_STYLUS, true, InputTime::now());
        let later = SERIAL_COUNTER.next_serial();
        assert!(
            (l.h.state.last_press).heard_by(&client, later, Instant::now()),
            "the stylus button"
        );
        l.h.state.stylus_button(&desc, BTN_STYLUS, false, InputTime::now());
        l.h.state.last_press.end();
        l.h.state.tip(&desc, &handle, true, InputTime::now());
        let later = SERIAL_COUNTER.next_serial();
        assert!((l.h.state.last_press).heard_by(&client, later, Instant::now()), "the tip");
    }

    #[test]
    fn a_tip_and_a_stylus_button_the_keyring_prompt_refused_let_go_off_it() {
        let mut h = crate::harness::Harness::new();
        let (_gcr, prompt) = crate::consent::tests::granted_prompt(&mut h);
        let desc = pen();
        let handle = h.state.tool_handle(&desc);
        let w = h.state.win(prompt.id).expect("the prompt");
        let (surface, r) = (w.wl_surface().clone(), w.frame_rect());
        h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        let now = InputTime::now();
        h.state.tool_mut(&desc).expect("the pen").focused = Some(surface);
        h.state.tip(&desc, &handle, true, now);
        h.state.stylus_button(&desc, BTN_STYLUS2, true, now);
        let by = crate::inputproto::InputSource::Other;
        assert_eq!(h.state.inputproto.consent_held, [(by, BTN_TOUCH), (by, BTN_STYLUS2)]);
        h.state.tool_mut(&desc).expect("the pen").focused = None;
        h.pointer_to(5.0, 5.0);
        h.state.tip(&desc, &handle, false, now);
        h.state.stylus_button(&desc, BTN_STYLUS2, false, now);
        assert!(h.state.inputproto.consent_held.is_empty(), "their ups off the prompt are let go");
    }

    #[test]
    fn stylus_buttons_stand_for_right_and_middle() {
        assert_eq!(emulated_button(BTN_STYLUS), Some(BTN_RIGHT));
        assert_eq!(emulated_button(BTN_STYLUS2), Some(BTN_MIDDLE));
        assert_eq!(emulated_button(BTN_STYLUS3), None);
        assert_eq!(emulated_button(BTN_LEFT), None);
    }
}
