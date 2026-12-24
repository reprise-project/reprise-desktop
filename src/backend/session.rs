use std::time::Duration;

use smithay::{
    backend::{
        drm::DrmNode,
        input::{InputEvent, InputTime},
        libinput::LibinputInputBackend,
        session::Session,
    },
    reexports::calloop::timer::{TimeoutAction, Timer},
};

use crate::compositor::State;

use super::gamma::{flush_gamma, read_lut};
use super::inherit::{First, Then, after_first};
use super::render::render_waiting;
use super::steps::{gated, on_quiet, watch};
use super::{Ask, Backend, Head, commit, inputfds, is_master, lock, schedule_all};

pub fn on_input(state: &mut State, mut event: InputEvent<LibinputInputBackend>) {
    match &mut event {
        InputEvent::DeviceAdded { device } => {
            state.pointers.added(device, &state.config);
            crate::tabletpad::added(state, device);
        }
        InputEvent::DeviceRemoved { device } => {
            crate::wake::forget_held(state, Some(crate::inputproto::InputSource::Physical));
            state.pointers.removed(device);
            crate::tabletpad::removed(state, device);
        }
        _ => {}
    }
    state.process_input(event)
}

pub(crate) fn pause(state: &mut State) {
    crate::wake::forget_held(state, None);
    state.cancel_drag();
    state.release_all_buttons(InputTime::now());
    state.stop_field_repeat();
    state.stop_media_repeat();
    // libinput holds back the releases its suspend makes until resume; the client would repeat
    // a held key all that time. Those late releases find the keys up and are absorbed.
    if let Some(keyboard) = state.seat.get_keyboard() {
        for code in keyboard.pressed_keys() {
            state.handle_key(code, false, InputTime::now());
        }
    }
    state.aids_reset();
    // The releases of keypad keys held now come only after resume.
    state.mousekeys_forget();
    crate::lockview::seat_away(state, true);
    // Under reprise-login, Switch User or another VT hands the screen to someone else.
    if state.login_link.is_some() && !state.console_locked() {
        crate::lockview::lock(state);
    }
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    log::info!("session paused");
    if let Some(t) = b.input_back.take() {
        state.handle.remove(t);
    }
    b.libinput.suspend();
    for (_, d) in b.devices.iter_mut() {
        d.drm.pause();
    }
    crate::outputmgmt::release_held(state);
}

pub(crate) fn activate(state: &mut State) {
    crate::lockview::seat_away(state, false);
    crate::greeterview::came_forward(state);
    crate::idle::resumed(state);
    state.redraw_top_dialog();
    state.ping_focused();
    let Some(b) = state.backend.as_mut() else {
        // Without a device modes settle at once.
        crate::outputmgmt::release_held(state);
        crate::wake::wait_for(state, state.scene.outputs().to_vec());
        return;
    };
    log::info!("session active");
    let now = std::time::Instant::now();
    for (_, d) in b.devices.iter_mut() {
        d.inherited = None;
        d.back.activated(now);
        if let Err(e) = d.drm.activate(false) {
            log::error!("drm activate: {e}");
        }
    }
    for s in b.surfaces.values_mut() {
        s.track.reset();
        s.hw.unlit = true;
        s.callback_timer = None;
    }
    // A resume through reprise-login unlocks while away, so a prompt nobody saw re-arms once the
    // picture is back.
    crate::wake::wait_for(state, state.scene.outputs().to_vec());
    on_quiet(state);
    for output in state.scene.outputs().to_vec() {
        crate::nightlight::output_on(state, &output);
    }
    schedule_all(state, Ask::Scene);
    input_back(state);
}

/// The wait before checking DRM master again on every device (`Return::master_wait`), or
/// `None` once each is master or has waited long enough.
pub(super) fn master_wait(b: &Backend) -> Option<Duration> {
    let now = std::time::Instant::now();
    (b.devices.iter())
        .filter_map(|(_, d)| d.back.master_wait(is_master(&d.drm), now))
        .min()
}

/// Releases the device files held through the pause one per loop turn, then resumes
/// libinput in a turn of its own: each release is a synchronous logind call and the resume
/// reopens every device, ~40 ms in one turn. The releases start once logind has handed DRM
/// master back (`Return::master_wait`); until then it answers them only when the switch ends.
pub(super) fn input_back(state: &mut State) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    if let Some(t) = b.input_back.take() {
        state.handle.remove(t);
    }
    let token = state
        .handle
        .insert_source(Timer::immediate(), |_, _, state| {
            let Some(b) = state.backend.as_mut() else {
                return TimeoutAction::Drop;
            };
            if let Some(poll) = master_wait(b) {
                return TimeoutAction::ToDuration(poll);
            }
            match inputfds::release_one(&mut b.session, &b.input_fds) {
                inputfds::Back::Released => return TimeoutAction::ToDuration(Duration::ZERO),
                inputfds::Back::Paused => {}
                inputfds::Back::Resume => {
                    let mut libinput = b.libinput.clone();
                    crate::power::input_back(state, |state| {
                        if libinput.resume().is_err() {
                            log::warn!("libinput did not resume");
                        }
                        crate::inputqueue::take_queued(state, libinput);
                    });
                }
            }
            if let Some(b) = state.backend.as_mut() {
                b.input_back = None;
            }
            TimeoutAction::Drop
        });
    match token {
        Ok(t) => b.input_back = Some(t),
        Err(e) => log::error!("input resume timer: {e}"),
    }
}

/// Turn everything on `node` off and start its outputs over, as a session return does.
pub(super) fn reset_outputs(state: &mut State, node: DrmNode) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    let Some(d) = b.devices.get_mut(node) else {
        return;
    };
    d.inherited = None;
    d.back.activated(std::time::Instant::now());
    for (_, s) in b.surfaces.iter_mut().filter(|(h, _)| h.node == node) {
        s.track.reset();
        s.hw.unlit = true;
    }
    on_quiet(state);
    schedule_all(state, Ask::Scene);
}

/// What became of the first frame of `head`'s output (`inherit::after_first`); nothing for a later
/// frame.
pub(super) fn first_frame(state: &mut State, head: Head, first: First) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    let Some(s) = b.surfaces.get_mut(&head).filter(|s| s.hw.unseen) else {
        return;
    };
    s.hw.unseen = first != First::Shown;
    let name = s.output.name();
    let others = (b.surfaces.iter()).any(|(h, s)| *h != head && h.node == head.node && s.hw.unseen);
    let Some(d) = b.devices.get_mut(head.node) else {
        return;
    };
    let unclaimed = d.inherited.as_ref().map(|lit| !lit.is_empty());
    match after_first(unclaimed, others, first) {
        Then::Keep => {}
        Then::End => d.inherited = None,
        Then::Reset => {
            log::warn!("{name}: its first frame was lost: resetting the device");
            reset_outputs(state, head.node);
        }
    }
}

/// Once the session is back, quiet and no commit is out: read back each of `node`'s CRTCs'
/// gamma, then send the device reset to its `commit-device` thread;
/// `device_reset_done` finishes the outputs. Another master may have left a CRTC lit on a
/// connector one of ours now claims, which fails every later commit.
pub(super) fn reset_device(state: &mut State, node: DrmNode) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    let busy = b.surfaces.values().any(|s| s.track.busy());
    let ready = b.devices.get(node).is_some_and(|d| d.back.ready());
    if !ready || !b.session.is_active() || busy || !b.quiet() {
        return;
    }
    gated(b, "device reset");
    let Some(d) = b.devices.get_mut(node) else {
        return;
    };
    for (&head, s) in b.surfaces.iter_mut().filter(|(h, _)| h.node == node) {
        // Another DRM master may have left its own LUT.
        if let Some(g) = s.hw.gamma {
            let ours = s.hw.lut.take();
            s.hw.lut = read_lut(&d.drm, head.crtc, &g, ours.clone());
            if s.hw.lut.is_none() && s.hw.wanted_lut.is_none() {
                s.hw.wanted_lut = ours;
            }
        }
    }
    d.back.sent();
    d.reset
        .track
        .sent(commit::Kind::Reset, std::time::Instant::now());
    if !d
        .reset
        .thread
        .send(commit::Job::Run(commit::Kind::Reset, ()))
    {
        log::error!("the device reset thread is gone; resetting on the main thread");
        d.reset.track.unsent();
        d.back.done(true);
        if let Err(e) = d.drm.reset_state() {
            log::warn!("drm reset: {e}");
        }
        finish_reset(state, node);
    }
    watch(state);
}

/// `node`'s reset commit returned: unless the session went away or came back again
/// meanwhile, re-read each of its outputs' state, zero its buffers' ages and drop the frame
/// whose vblank `Track::reset` forgot, then let the outputs render.
pub(super) fn device_reset_done(state: &mut State, node: DrmNode, done: commit::Done<()>) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    let active = b.session.is_active();
    let Some(d) = b.devices.get_mut(node) else {
        return;
    };
    d.reset
        .track
        .done(done.result.is_ok(), std::time::Instant::now());
    let took = done.ended.saturating_duration_since(done.started);
    match &done.result {
        Ok(()) => log::debug!("device reset in {took:?}"),
        Err(e) => log::warn!("drm reset: {e}"),
    }
    if d.back.done(active) {
        finish_reset(state, node);
    }
    on_quiet(state);
}

fn finish_reset(state: &mut State, node: DrmNode) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    gated(b, "output state read");
    for (_, s) in b.surfaces.iter().filter(|(h, _)| h.node == node) {
        // Held buffers may be kept: `due` renders nothing until the return is handled and every
        // render is queued in its own turn, so no pre-reset frame is queued after this.
        debug_assert!(!s.track.busy(), "a commit job outlived the device reset");
        let mut c = lock(&s.compositor);
        if let Err(e) = c.reset_state() {
            log::warn!("{}: reset state: {e}", s.output.name());
        }
        c.reset_buffer_ages_keep_held();
        if let Err(e) = c.frame_submitted() {
            log::warn!("{}: drop pending frame: {e}", s.output.name());
        }
    }
    let heads: Vec<Head> = (b.surfaces.keys().copied())
        .filter(|h| h.node == node)
        .collect();
    for head in heads {
        flush_gamma(state, head);
    }
    render_waiting(state);
}
