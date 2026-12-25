//! wlr-virtual-pointer-unstable-v1: pointers a client drives (wlrctl, remote desktop servers), fed
//! through `State::device_moved_by` and its kind like a real mouse's.
//!
//! Follows niri's `src/protocols/virtual_pointer.rs` (GPL-3.0-or-later), with the handler folded
//! into `State`, an early scroll source kept for the frame (wheel if none, as wlroots does),
//! absolute motion resolved onto the bound output, and held buttons released when the pointer goes.

use std::sync::Mutex;

use smithay::{
    backend::input::{Axis, AxisSource, ButtonState, InputTime},
    input::pointer::AxisFrame,
    output::Output,
    reexports::{
        wayland_protocols_wlr::virtual_pointer::v1::server::{
            zwlr_virtual_pointer_manager_v1::{self, ZwlrVirtualPointerManagerV1},
            zwlr_virtual_pointer_v1::{self, ZwlrVirtualPointerV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, WEnum, backend::ClientId,
            protocol::wl_pointer,
        },
    },
    utils::Point,
    wayland::{Dispatch2, GlobalDispatch2},
};

use crate::{compositor::State, inputproto::InputSource};

const VERSION: u32 = 2;

pub struct VirtualPointerManagerState;

impl VirtualPointerManagerState {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, ZwlrVirtualPointerManagerV1, _>(VERSION, ManagerGlobal);
        VirtualPointerManagerState
    }
}

pub struct ManagerGlobal;
pub struct ManagerData;

/// Its output, if the client named one, and the scroll frame being built.
pub struct PointerData {
    output: Option<Output>,
    pending: Mutex<PendingAxis>,
    /// The buttons it holds down, let go of when it goes; a press past [`HELD_CAP`] is dropped.
    held: Mutex<Vec<u32>>,
}

const HELD_CAP: usize = 32;

#[derive(Default)]
struct PendingAxis {
    frame: Option<AxisFrame>,
    source: Option<AxisSource>,
}

impl PendingAxis {
    fn update(&mut self, time: u32, f: impl FnOnce(AxisFrame) -> AxisFrame) {
        let frame =
            self.frame.take().unwrap_or_else(|| AxisFrame::new(InputTime::from_millis(time)));
        self.frame = Some(f(frame));
    }

    fn finish(&mut self) -> Option<AxisFrame> {
        let source = self.source.take().unwrap_or(AxisSource::Wheel);
        self.frame.take().map(|f| f.source(source))
    }
}

impl GlobalDispatch2<ZwlrVirtualPointerManagerV1, State> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _handle: &DisplayHandle,
        _client: &Client,
        manager: New<ZwlrVirtualPointerManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(manager, ManagerData);
    }

    fn can_view(&self, client: &Client) -> bool {
        crate::sandbox::client_may_see(client, "zwlr_virtual_pointer_manager_v1")
    }
}

impl Dispatch2<ZwlrVirtualPointerManagerV1, State> for ManagerData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &ZwlrVirtualPointerManagerV1,
        request: zwlr_virtual_pointer_manager_v1::Request,
        _dhandle: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let (id, output) = match request {
            zwlr_virtual_pointer_manager_v1::Request::CreateVirtualPointer { id, .. } => (id, None),
            zwlr_virtual_pointer_manager_v1::Request::CreateVirtualPointerWithOutput {
                output,
                id,
                ..
            } => (id, output.as_ref().and_then(Output::from_resource)),
            zwlr_virtual_pointer_manager_v1::Request::Destroy => return,
            _ => unreachable!(),
        };
        data_init
            .init(id, PointerData { output, pending: Mutex::default(), held: Mutex::default() });
    }
}

fn axis_of(resource: &ZwlrVirtualPointerV1, axis: WEnum<wl_pointer::Axis>) -> Option<Axis> {
    match axis {
        WEnum::Value(wl_pointer::Axis::VerticalScroll) => Some(Axis::Vertical),
        WEnum::Value(wl_pointer::Axis::HorizontalScroll) => Some(Axis::Horizontal),
        _ => {
            resource.post_error(zwlr_virtual_pointer_v1::Error::InvalidAxis, "invalid axis");
            None
        }
    }
}

impl Dispatch2<ZwlrVirtualPointerV1, State> for PointerData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &ZwlrVirtualPointerV1,
        request: zwlr_virtual_pointer_v1::Request,
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let device = || format!("wlr virtual pointer {}", resource.id());
        match request {
            zwlr_virtual_pointer_v1::Request::Motion { time, dx, dy } => {
                let delta = (dx, dy).into();
                state.with_source(InputSource::Other, |s| {
                    crate::idle::notify_activity(s);
                    s.device_moved_by(delta, delta, InputTime::from_millis(time));
                });
            }
            zwlr_virtual_pointer_v1::Request::MotionAbsolute { time, x, y, x_extent, y_extent } => {
                if x_extent == 0 || y_extent == 0 {
                    return;
                }
                let r = (self.output.as_ref())
                    .map(|o| state.layout_box(Some(o)))
                    .filter(|r| r.width > 0)
                    .unwrap_or_else(|| state.layout_box(None));
                let across = |at: u32, extent: u32, length: i32| {
                    f64::from(at) / f64::from(extent) * f64::from(length)
                };
                let pos = Point::from((r.x, r.y)).to_f64()
                    + Point::from((across(x, x_extent, r.width), across(y, y_extent, r.height)));
                state.with_source(InputSource::Other, |s| {
                    crate::idle::notify_activity(s);
                    s.device_moved_to(pos, device(), InputTime::from_millis(time));
                });
            }
            zwlr_virtual_pointer_v1::Request::Button { time, button, state: pressed } => {
                // wlroots reads the state as a C boolean: anything but released presses.
                let pressed = match pressed {
                    WEnum::Value(wl_pointer::ButtonState::Released) => ButtonState::Released,
                    _ => ButtonState::Pressed,
                };
                let mut held = self.held.lock().unwrap();
                if pressed == ButtonState::Released {
                    held.retain(|&b| b != button);
                } else if !held.contains(&button) {
                    if held.len() >= HELD_CAP {
                        log::debug!(
                            "virtual pointer: ignoring button {button:#x} past {HELD_CAP} held"
                        );
                        return;
                    }
                    held.push(button);
                }
                drop(held);
                state.with_source(InputSource::Other, |s| {
                    s.settle_pointer();
                    s.flush_motion();
                    crate::idle::notify_activity(s);
                    s.handle_button(button, pressed, InputTime::from_millis(time));
                    crate::access::touch(s);
                });
            }
            zwlr_virtual_pointer_v1::Request::Axis { time, axis, value } => {
                if let Some(axis) = axis_of(resource, axis) {
                    let mut p = self.pending.lock().unwrap();
                    p.update(time, |f| f.value(axis, value));
                }
            }
            zwlr_virtual_pointer_v1::Request::AxisDiscrete { time, axis, value, discrete } => {
                if let Some(axis) = axis_of(resource, axis) {
                    let mut p = self.pending.lock().unwrap();
                    p.update(time, |f| {
                        f.value(axis, value).v120(axis, discrete.saturating_mul(120))
                    });
                }
            }
            zwlr_virtual_pointer_v1::Request::AxisStop { time, axis } => {
                if let Some(axis) = axis_of(resource, axis) {
                    let mut p = self.pending.lock().unwrap();
                    p.update(time, |f| f.stop(axis));
                }
            }
            zwlr_virtual_pointer_v1::Request::AxisSource { axis_source } => {
                let source = match axis_source {
                    WEnum::Value(wl_pointer::AxisSource::Wheel) => AxisSource::Wheel,
                    WEnum::Value(wl_pointer::AxisSource::Finger) => AxisSource::Finger,
                    WEnum::Value(wl_pointer::AxisSource::Continuous) => AxisSource::Continuous,
                    WEnum::Value(wl_pointer::AxisSource::WheelTilt) => AxisSource::WheelTilt,
                    _ => {
                        resource.post_error(
                            zwlr_virtual_pointer_v1::Error::InvalidAxisSource,
                            "invalid axis source",
                        );
                        return;
                    }
                };
                self.pending.lock().unwrap().source = Some(source);
            }
            zwlr_virtual_pointer_v1::Request::Frame => {
                let frame = self.pending.lock().unwrap().finish();
                if let Some(frame) = frame {
                    let v120 = frame.v120.map(|(h, v)| [h.into(), v.into()]);
                    state.with_source(InputSource::Other, |s| {
                        s.settle_pointer();
                        s.flush_motion();
                        crate::idle::notify_activity(s);
                        s.device_scrolled(
                            device(),
                            frame.source.unwrap_or(AxisSource::Wheel),
                            [Some(frame.axis.0), Some(frame.axis.1)],
                            [v120.map(|v| v[0]), v120.map(|v| v[1])],
                            frame.time,
                        );
                    });
                }
            }
            zwlr_virtual_pointer_v1::Request::Destroy => {}
            _ => unreachable!(),
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, _resource: &ZwlrVirtualPointerV1) {
        let held = std::mem::take(&mut *self.held.lock().unwrap());
        state.with_source(InputSource::Other, |s| {
            for b in held {
                s.handle_button(b, ButtonState::Released, InputTime::now());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absolute_move_spans_the_output_it_is_bound_to_or_the_layout() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1920, 1080);
        h.output("TEST-2", 1280, 1024);
        let mut c = h.connect();
        for (output, at) in [(Some(1), (2560.0, 512.0)), (None, (1600.0, 540.0))] {
            let vp = c.virtual_pointer(output);
            vp.motion_absolute(0, 640, 512, 1280, 1024);
            vp.motion_absolute(0, 1, 1, 0, 1024);
            h.roundtrip(&mut c);
            assert_eq!(h.state.pointer_location(), at.into(), "output {output:?}");
        }
    }

    #[test]
    fn a_scroll_source_sent_first_reaches_the_frame() {
        let mut p = PendingAxis { source: Some(AxisSource::Finger), ..Default::default() };
        p.update(5, |f| f.value(Axis::Vertical, 3.0));
        let f = p.finish().unwrap();
        assert_eq!(f.source, Some(AxisSource::Finger));
        assert_eq!(f.axis, (0.0, 3.0));
        assert!(p.finish().is_none(), "the frame is spent");
        p.update(6, |f| f.value(Axis::Horizontal, 1.0));
        assert_eq!(p.finish().unwrap().source, Some(AxisSource::Wheel));
    }
}
