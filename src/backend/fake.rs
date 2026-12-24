//! Connectors for tests: an output in `State::test_heads` is a head that `disable` parks and
//! `enable` drives again in the mode it asks (or queues or refuses, as `State::test_enable` says
//! for a mode), with the modes the harness gave it. A parked head's commit thread ends with the
//! loop's turn; an enable before that is queued. `State::test_modes` says what a mode change does.

use smithay::output::Output;

use super::{Enable, HeadState, VrrSet};
use crate::{compositor::State, output::ModeInfo};

pub(super) fn heads(state: &State) -> Vec<HeadState> {
    let mut heads: Vec<HeadState> = (state.test_heads.iter())
        .map(|o| {
            let enabled = state.scene.outputs().contains(o);
            let modes = o.modes();
            HeadState {
                output: o.clone(),
                enabled,
                modes: (modes.iter())
                    .map(|m| ModeInfo {
                        width: m.size.w,
                        height: m.size.h,
                        refresh_mhz: m.refresh,
                        preferred: o.preferred_mode() == Some(*m),
                    })
                    .collect(),
                current: (modes.iter())
                    .position(|m| Some(*m) == o.current_mode())
                    .filter(|_| enabled),
                vrr_capable: state.test_vrr.capable,
                vrr_on: state.test_vrr.on.contains(&o.name()),
            }
        })
        .collect();
    heads.sort_by_key(|h| h.output.name());
    heads
}

pub(super) fn enable(state: &mut State, output: &Output, index: usize) -> Enable {
    if !state.test_heads.contains(output) {
        return Enable::Refused;
    }
    let retiring = (state.test_retiring.contains(output)).then_some(Enable::Queued);
    let told = (state.test_enable.iter()).find(|(i, _)| *i == index);
    if let Some(answer) = told.map(|(_, answer)| *answer).or(retiring) {
        if answer == Enable::Queued && !state.test_reenable.contains(output) {
            state.test_reenable.push(output.clone());
        }
        return answer;
    }
    if !state.scene.outputs().contains(output) {
        let mode = output.modes().get(index).copied();
        output.change_current_state(mode, None, None, None);
        state.scene.add_output(output);
    }
    Enable::Driven
}

pub(super) fn disable(state: &mut State, output: &Output) -> bool {
    if !state.test_heads.contains(output) || !state.scene.outputs().contains(output) {
        return false;
    }
    state.scene.remove_output(output);
    state.test_retiring.push(output.clone());
    let output = output.clone();
    (state.handle).insert_idle(move |state| retired(state, &output));
    true
}

/// `output`'s commit thread ended: an enable queued meanwhile runs, as `Step::Reenable` does.
fn retired(state: &mut State, output: &Output) {
    state.test_retiring.retain(|o| o != output);
    let queued = state.test_reenable.iter().position(|o| o == output);
    if queued.map(|i| state.test_reenable.remove(i)).is_some() && state.test_heads.contains(output)
    {
        state.set_in_layout(output, true);
    }
}

/// What a test head does with a mode change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Modes {
    /// Refused: no device to set it on.
    #[default]
    Refused,
    /// Refused until `idle` runs the retries, as while a commit holds the display.
    Busy,
    Taken,
    /// The next mode change takes and leaves the display `Busy`, as a modeset still committing
    /// does.
    TakenOnce,
}

pub(super) fn set_mode(state: &mut State, output: &Output, index: usize) -> bool {
    let Some(&mode) = output.modes().get(index) else {
        return false;
    };
    if !state.test_heads.contains(output)
        || !matches!(state.test_modes, Modes::Taken | Modes::TakenOnce)
    {
        return false;
    }
    if state.test_modes == Modes::TakenOnce {
        state.test_modes = Modes::Busy;
    }
    output.change_current_state(Some(mode), None, None, None);
    true
}

/// Modes settle unless the display is `Busy`.
pub(super) fn modes_settle(state: &State) -> bool {
    state.test_modes != Modes::Busy
}

pub(super) fn retry_mode(state: &mut State, output: &Output, index: usize) {
    if state.test_modes == Modes::Busy {
        state.test_mode_retries.push((output.clone(), index));
    }
}

/// What test heads do with VRR: `capable` ones take it unless `busy`.
#[derive(Debug, Default)]
pub struct Vrr {
    pub capable: bool,
    pub busy: bool,
    /// The outputs running VRR.
    pub on: Vec<String>,
    /// Each change taken, in order.
    pub set: Vec<(String, bool)>,
}

fn driven(state: &State, output: &Output) -> bool {
    state.test_heads.contains(output) && state.scene.outputs().contains(output)
}

pub(super) fn try_vrr(state: &mut State, output: &Output, on: bool) -> VrrSet {
    if !driven(state, output) {
        return VrrSet::Refused;
    }
    let (v, name) = (&mut state.test_vrr, output.name());
    if v.on.contains(&name) == on {
        return VrrSet::Done;
    }
    if on && !v.capable {
        return VrrSet::Refused;
    }
    if v.busy {
        return VrrSet::Busy;
    }
    match on {
        true => v.on.push(name.clone()),
        false => v.on.retain(|n| *n != name),
    }
    v.set.push((name, on));
    VrrSet::Done
}

pub(super) fn vrr_of(state: &State, output: &Output) -> Option<(bool, bool)> {
    let v = &state.test_vrr;
    driven(state, output).then(|| (v.capable, v.on.contains(&output.name())))
}

/// The display goes idle: mode and VRR changes take, and the ones refused while busy and the
/// output-management changes held run as `Step::Mode` and `on_quiet` run them.
pub fn idle(state: &mut State) {
    state.test_modes = Modes::Taken;
    state.test_vrr.busy = false;
    if state.vrr_stale {
        state.sync_vrr();
    }
    for (output, index) in std::mem::take(&mut state.test_mode_retries) {
        if set_mode(state, &output, index) {
            state.update_layout();
        }
    }
    if state.outputs_mgmt.holds() {
        crate::outputmgmt::release_held(state);
    }
}

/// Whether test output `output` is on; None for one with no power state.
pub(super) fn power_of(state: &State, output: &Output) -> Option<bool> {
    (state.test_power.iter())
        .find(|(o, _)| o == output)
        .map(|(_, on)| *on)
}

/// Switch test output `output` on or off; whether it has a power state.
pub(super) fn set_power(state: &mut State, output: &Output, on: bool) -> bool {
    let Some(p) = state.test_power.iter_mut().find(|(o, _)| o == output) else {
        return false;
    };
    p.1 = on;
    true
}
