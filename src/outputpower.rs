//! wlr-output-power-management-v1: `wlopm` and idle daemons switch an output's scanout off and on.

use smithay::{
    output::{Output, WeakOutput},
    reexports::{
        wayland_protocols_wlr::output_power_management::v1::server::{
            zwlr_output_power_manager_v1::{self, ZwlrOutputPowerManagerV1},
            zwlr_output_power_v1::{self, Mode, ZwlrOutputPowerV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, WEnum, backend::ClientId,
        },
    },
    wayland::{Dispatch2, GlobalDispatch2},
};

use crate::{backend::output_power, compositor::State};

const VERSION: u32 = 1;

/// Each live object with the mode it was last sent.
pub struct OutputPowerState {
    controls: Vec<(ZwlrOutputPowerV1, bool)>,
}

struct ManagerGlobal;

struct ManagerData;

struct PowerData {
    output: WeakOutput,
}

impl OutputPowerState {
    pub fn new(dh: &DisplayHandle) -> OutputPowerState {
        dh.create_global::<State, ZwlrOutputPowerManagerV1, _>(VERSION, ManagerGlobal);
        OutputPowerState { controls: Vec::new() }
    }

    /// Send the mode to every object whose output changed power since it last heard.
    pub fn refresh(state: &mut State) {
        let mut controls = std::mem::take(&mut state.idle.output_power.controls);
        for (control, sent) in &mut controls {
            let Some(output) = output_of(control) else {
                continue;
            };
            if let Some(on) = output_power(state, &output) {
                announce(control, sent, on);
            }
        }
        state.idle.output_power.controls = controls;
    }

    fn forget(&mut self, control: &ZwlrOutputPowerV1) {
        self.controls.retain(|(c, _)| c != control);
    }
}

fn output_of(control: &ZwlrOutputPowerV1) -> Option<Output> {
    control.data::<PowerData>()?.output.upgrade()
}

fn mode(on: bool) -> Mode {
    if on { Mode::On } else { Mode::Off }
}

fn announce(control: &ZwlrOutputPowerV1, sent: &mut bool, on: bool) {
    if *sent != on {
        control.mode(mode(on));
        *sent = on;
    }
}

impl GlobalDispatch2<ZwlrOutputPowerManagerV1, State> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrOutputPowerManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, ManagerData);
    }

    fn can_view(&self, client: &Client) -> bool {
        crate::sandbox::client_may_see(client, "zwlr_output_power_manager_v1")
    }
}

impl Dispatch2<ZwlrOutputPowerManagerV1, State> for ManagerData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &ZwlrOutputPowerManagerV1,
        request: zwlr_output_power_manager_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let zwlr_output_power_manager_v1::Request::GetOutputPower { id, output } = request else {
            return;
        };
        let output = Output::from_resource(&output);
        let weak = output.as_ref().map(Output::downgrade).unwrap_or_default();
        let control = data_init.init(id, PowerData { output: weak });
        match output.and_then(|o| output_power(state, &o)) {
            Some(on) => {
                control.mode(mode(on));
                state.idle.output_power.controls.push((control, on));
            }
            None => control.failed(),
        }
    }
}

impl Dispatch2<ZwlrOutputPowerV1, State> for PowerData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &ZwlrOutputPowerV1,
        request: zwlr_output_power_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let zwlr_output_power_v1::Request::SetMode { mode } = request else {
            return;
        };
        let on = match mode {
            WEnum::Value(Mode::On) => true,
            WEnum::Value(Mode::Off) => false,
            _ => return,
        };
        let Some(output) = self.output.upgrade() else {
            resource.failed();
            state.idle.output_power.forget(resource);
            return;
        };
        state.set_output_power(&output, on);
        let Some(on) = output_power(state, &output) else {
            resource.failed();
            state.idle.output_power.forget(resource);
            return;
        };
        for (control, sent) in &mut state.idle.output_power.controls {
            if output_of(control).is_some_and(|o| o == output) {
                announce(control, sent, on);
            }
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ZwlrOutputPowerV1) {
        state.idle.output_power.forget(resource);
    }
}
