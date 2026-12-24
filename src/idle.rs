//! ext-idle-notify-v1, idle-inhibit-v1, wlr-output-power-management-v1 and
//! the compositor's own idle timer: start the screen saver after
//! `blank_after` seconds of no input (`saverview`), lock after
//! `lock_after` (dimming the desktop to grey over the `lock_fade` seconds
//! before that), power every output off after `screen_off_after`, run the
//! standby command after `suspend_after`, all paused while the session is
//! unlocked and any client holds an idle inhibitor or an
//! `org.freedesktop.ScreenSaver` cookie or a screen recording runs (for
//! [`RECORDING_HOLD`]). A fullscreen window on screen holds off only the saver; the other steps keep their timeouts. A remote-control
//! session holds off screen-off and suspend, even while locked. A remote client
//! elsewhere (`power::remote_elsewhere`) or a session off the seat holds off suspend.
//! The timeouts are `Config::idle_for` the current power source
//! (`power::PowerState::on_battery`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use smithay::{
    backend::input::{InputBackend, InputEvent, Keycode},
    output::Output,
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        wayland_server::{DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    },
    wayland::{
        compositor::{HookId, add_destruction_hook, get_parent, remove_destruction_hook},
        idle_inhibit::{IdleInhibitHandler, IdleInhibitManagerState},
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
    },
};

use reprisescene::RectId;

use crate::compositor::State;
use crate::config::IdleConfig;
use crate::outputpower::{OutputPowerHandler, OutputPowerState};

/// When the dim before the lock starts, in ms of idle time; 0 when there
/// is no dim (no lock, or `lock_fade` 0). A fade longer than `lock_after`
/// starts at once and is cut short by the lock. Never 0 while a dim is
/// wanted: `pending` reads 0 as disabled.
pub fn dim_after_ms(cfg: &IdleConfig) -> u64 {
    if cfg.lock_after == 0 || cfg.lock_fade == 0 {
        return 0;
    }
    (cfg.lock_after as u64 * 1000)
        .saturating_sub(cfg.lock_fade as u64 * 1000)
        .max(1)
}

/// Indices into `outputs` the idle timer should act on. Each entry is
/// `(on, recorded)`: whether that output is on right now, and whether the
/// timer is the one that switched it off. Switching off takes every output
/// that is currently on; waking takes only the recorded ones that are still
/// off, so an output a client switched off (`wlopm --off`) stays dark.
pub fn power_targets(outputs: &[(bool, bool)], on: bool) -> Vec<usize> {
    outputs
        .iter()
        .enumerate()
        .filter(|&(_, &(enabled, rec))| if on { rec && !enabled } else { enabled })
        .map(|(i, _)| i)
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Steps {
    pub locked_fired: bool,
    /// Outputs are powered off by the idle timer (not by a client through
    /// output-power-management).
    pub screen_off: bool,
    pub blanked: bool,
    pub suspended: bool,
    pub dimming: bool,
}

impl Steps {
    /// Milliseconds from now until the next idle deadline, or `None` when
    /// nothing is pending: every timeout disabled, every pending step
    /// already fired, or `inhibited`. `elapsed_ms` is the time since the
    /// last input; `saver_ms` the saver's own count, `None` while it is held.
    pub fn next_deadline_ms(
        &self,
        cfg: &IdleConfig,
        elapsed_ms: u64,
        saver_ms: Option<u64>,
        inhibited: bool,
    ) -> Option<u64> {
        if inhibited {
            return None;
        }
        let pending = |after_ms: u64, done: bool| -> Option<u64> {
            if after_ms == 0 || done {
                None
            } else {
                Some(after_ms.saturating_sub(elapsed_ms))
            }
        };
        let s = |after_s: u32| after_s as u64 * 1000;
        [
            pending(s(cfg.lock_after), self.locked_fired),
            pending(s(cfg.screen_off_after), self.screen_off),
            saver_ms.and_then(|ms| {
                (cfg.blank_after > 0 && !self.blanked)
                    .then(|| s(cfg.blank_after).saturating_sub(ms))
            }),
            pending(s(cfg.suspend_after), self.suspended),
            pending(dim_after_ms(cfg), self.dimming),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    pub fn is_idle(&self) -> bool {
        self.blanked || self.dimming || self.locked_fired || self.screen_off || self.suspended
    }

    /// The machine woke from sleep: the standby step may run again.
    pub fn resumed(&mut self) {
        self.suspended = false;
    }
}

/// How often activity reaches the idle-notify clients: each time walks
/// every client's seat, which a 1000 Hz mouse would do 1000 times a
/// second. The last activity of a burst still reaches them, at most this
/// late.
const NOTIFY_EVERY: Duration = Duration::from_millis(50);

/// How long past the last input a screen recording holds the idle steps off, so one left running
/// cannot keep the desktop unlocked for good.
const RECORDING_HOLD: Duration = Duration::from_secs(2 * 60 * 60);

pub struct IdleState {
    pub notifier: IdleNotifierState<State>,
    notified_at: Option<Instant>,
    notify_timer: Option<RegistrationToken>,
    _inhibit: IdleInhibitManagerState,
    pub output_power: OutputPowerState,
    timer: Option<RegistrationToken>,
    /// Live idle-inhibit-v1 inhibitors by surface: how many, and the hook that drops the entry
    /// with its surface.
    inhibitors: HashMap<WlSurface, (usize, HookId)>,
    /// An inhibitor came or went this loop turn; `turn_end` applies it once.
    inhibitors_changed: bool,
    /// Some peer holds an `org.freedesktop.ScreenSaver` cookie. No surface
    /// stands behind it, so it counts whatever is on screen.
    /// Set by the tray's ScreenSaver service (`tray::screensaver`).
    pub bus_inhibited: bool,
    since_activity: Instant,
    /// The last input itself, which the end of a hold leaves alone.
    last_input: Instant,
    /// The later of the last input and the end of the last fullscreen hold:
    /// the saver counts from here, so it does not start the moment a video
    /// leaves fullscreen.
    saver_since: Instant,
    /// What `inhibition_changed` last saw of `saver_held`.
    was_saver_held: bool,
    /// What `inhibition_changed` last told the notifier, so only a real
    /// change restarts the countdown.
    was_inhibited: bool,
    pub steps: Steps,
    /// `arm` ran since the last change to the steps: activity alone then
    /// leaves the timer as it is (it fires, finds nothing due and arms the
    /// remainder) instead of a new timer per input event.
    deadline_current: bool,
    dim: Vec<RectId>,
    dim_since: Instant,
    powered_off: Vec<Output>,
    /// The key whose press turned the screens off, until its next event.
    off_key: Option<Keycode>,
    /// Set while the last key event is a press that lifted the dark.
    lit_by: Option<Keycode>,
    /// The Console side's own clock in lock mode, which only the computer's input restarts.
    console: ConsoleIdle,
}

/// Lock mode's Console side idles on its own: only screen-off, after `screen_off_after`,
/// whatever the remote side runs or holds.
#[derive(Default)]
struct ConsoleIdle {
    since: Option<Instant>,
    /// The timer powered the Console outputs off.
    off: bool,
    timer: Option<RegistrationToken>,
}

impl IdleState {
    /// Whether the last input came `d` ago or longer.
    pub fn quiet_for(&self, d: Duration) -> bool {
        self.since_activity.elapsed() >= d
    }

    pub fn new(
        dh: &DisplayHandle,
        handle: smithay::reexports::calloop::LoopHandle<'static, State>,
    ) -> IdleState {
        IdleState {
            notifier: IdleNotifierState::new_with_filter(
                dh,
                handle,
                crate::sandbox::filter("ext_idle_notifier_v1"),
            ),
            notified_at: None,
            notify_timer: None,
            _inhibit: IdleInhibitManagerState::new::<State>(dh),
            output_power: OutputPowerState::new::<State, _>(
                dh,
                crate::sandbox::filter("zwlr_output_power_manager_v1"),
            ),
            timer: None,
            inhibitors: HashMap::new(),
            inhibitors_changed: false,
            bus_inhibited: false,
            since_activity: Instant::now(),
            last_input: Instant::now(),
            saver_since: Instant::now(),
            was_saver_held: false,
            was_inhibited: false,
            steps: Steps::default(),
            deadline_current: false,
            dim: Vec::new(),
            dim_since: Instant::now(),
            powered_off: Vec::new(),
            off_key: None,
            lit_by: None,
            console: ConsoleIdle::default(),
        }
    }
}

/// Whether `event` is the user's doing: everything but devices coming
/// and going and switches (a lid that closes is no activity; one that
/// opens wakes the outputs itself).
pub fn is_activity<B: InputBackend>(event: &InputEvent<B>) -> bool {
    !matches!(
        event,
        InputEvent::DeviceAdded { .. }
            | InputEvent::DeviceRemoved { .. }
            | InputEvent::SwitchToggle { .. }
            | InputEvent::Special(_)
    )
}

pub fn setup(state: &mut State) {
    notify_activity(state);
}

fn root_of(s: &WlSurface) -> WlSurface {
    let mut root = s.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

#[cfg(test)]
thread_local! {
    static SHOWS_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Whether an inhibitor on `s` counts: `s` is part of a window, layer surface or popup that
/// shows.
fn shows(state: &State, s: &WlSurface) -> bool {
    #[cfg(test)]
    SHOWS_CALLS.set(SHOWS_CALLS.get() + 1);
    if !s.is_alive() {
        return false;
    }
    let root = root_of(s);
    match state.window_for_surface(&root) {
        Some(w) => {
            state.win(w).is_some_and(|w| w.mapped && !w.hidden()) && state.on_current_desktop(w)
        }
        None => match state.popups.find_popup(&root) {
            Some(popup) => smithay::desktop::find_popup_root_surface(&popup)
                .is_ok_and(|top| top != root && shows(state, &top)),
            None => crate::layer::is_mapped_layer(state, &root),
        },
    }
}

/// What is left of a running screen recording's hold; None without one.
fn recording_hold(state: &State) -> Option<Duration> {
    let running = (state.recording.as_ref()).is_some_and(|r| r.runs());
    let left = RECORDING_HOLD.checked_sub(state.idle.last_input.elapsed())?;
    (running && !left.is_zero()).then_some(left)
}

/// Whether anything holds the idle timer off: an
/// `org.freedesktop.ScreenSaver` cookie, a screen recording, or a live
/// idle-inhibit-v1 inhibitor whose surface shows. Nothing does while the desktop is
/// locked: the lock covers every surface, and a client cannot hold the
/// lock or the screen-off step off with something nobody can see.
fn inhibited(state: &State) -> bool {
    if state.desktop_locked() {
        return false;
    }
    state.idle.bus_inhibited
        || recording_hold(state).is_some()
        || state.idle.inhibitors.keys().any(|s| shows(state, s))
}

/// Whether a fullscreen window shows, which holds the saver off. A video
/// player without an idle inhibitor counts; the desktop's lock covers it.
fn saver_held(state: &State) -> bool {
    !state.desktop_locked()
        && state
            .windows
            .iter()
            .any(|w| w.fullscreen && w.mapped && !w.hidden() && state.on_current_desktop(w.id))
}

/// The saver's elapsed ms, `None` while a fullscreen window holds it off.
fn saver_ms(state: &State) -> Option<u64> {
    (!saver_held(state)).then(|| state.idle.saver_since.elapsed().as_millis() as u64)
}

/// Tell idle-notify clients, and restart our own countdown from zero once
/// the last inhibitor goes away (time spent inhibited does not count).
/// Called after a turn in which an inhibitor came or went
/// ([`inhibitors_settle`]), when a window maps, unmaps or
/// minimizes, when the desktop shown changes, when the session locks or
/// unlocks, when a screen recording starts, stops or outlasts its hold,
/// and when the desktop's lock changes sides (lock mode starts or
/// ends), since those change which inhibitors count. The same changes
/// cover or bare the desktop widgets, suspend or wake windows and blank or
/// bare captured ones, which hear of them here.
pub fn inhibition_changed(state: &mut State) {
    state.widgets_cover_changed();
    state.mark_all_suspended();
    crate::capture::locks_changed(state);
    let held = saver_held(state);
    if held != state.idle.was_saver_held {
        log::info!(
            "idle: saver {}",
            if held {
                "held by a fullscreen window"
            } else {
                "released"
            }
        );
        state.idle.was_saver_held = held;
        if !held {
            state.idle.saver_since = Instant::now();
        }
        arm(state);
    }
    let inhibited = inhibited(state);
    if inhibited == state.idle.was_inhibited {
        return;
    }
    log::info!(
        "idle: {}",
        if inhibited {
            "inhibited"
        } else {
            "no longer inhibited"
        }
    );
    state.idle.was_inhibited = inhibited;
    state.idle.notifier.set_is_inhibited(inhibited);
    if !inhibited {
        state.idle.since_activity = Instant::now();
        state.idle.saver_since = Instant::now();
    }
    arm(state);
}

/// Applies the inhibitors that came or went this turn, once: a client's batch of requests costs
/// one scan instead of one per request. Run from `State::turn_end`.
pub fn inhibitors_settle(state: &mut State) {
    if std::mem::take(&mut state.idle.inhibitors_changed) {
        log::debug!(
            "idle inhibitors on {} surface(s)",
            state.idle.inhibitors.len()
        );
        inhibition_changed(state);
    }
}

/// Whether the idle steps hide the desktop: the saver, the dim or screen-off.
fn dark(state: &State) -> bool {
    let steps = &state.idle.steps;
    let covered = !state.idle.dim.is_empty() || crate::saverview::running(state);
    steps.blanked || steps.screen_off || covered
}

/// Called from every input path before the input is handled: lifts the blank and the dim, powers
/// the outputs back on, runs the clocks of balloons with buttons, restarts the countdown, and
/// tells `wake` whether it lifted the dark. In
/// lock mode the computer's own input restarts only the Console side's clock, and the rest wakes
/// only the Remote outputs.
pub fn notify_activity(state: &mut State) {
    if crate::console::physical(state) {
        crate::wake::activity(state, false);
        console_activity(state);
        return;
    }
    notify_clients(state);
    crate::notifyview::input(state);
    restart(state);
}

/// [`notify_activity`] for the key `code`, before it is handled. The release of the key that turned
/// the screens off is no activity; every press is.
pub fn key_activity(state: &mut State, code: Keycode, pressed: bool) {
    let turned_off = state.idle.off_key.take_if(|k| *k == code).is_some();
    if turned_off && !pressed {
        return;
    }
    let off = match crate::console::physical(state) {
        true => state.idle.console.off,
        false => dark(state),
    };
    state.idle.lit_by = (pressed && off).then_some(code);
    notify_activity(state);
}

/// Nothing when the press of `code` just lifted the dark: under the lock, where `wake` swallows no
/// press, the key would darken the screens it lit.
pub fn key_screen_off(state: &mut State, origin: crate::lockview::Origin, code: Keycode) {
    if state.idle.lit_by == Some(code) {
        return;
    }
    log::info!("power: screens off by key");
    state.idle.off_key = Some(code);
    screen_off_by(state, origin);
}

/// The desktop's lock came down with no input (a fingerprint, logind, a locker's own check): the
/// idle steps restart and the dark lifts as on activity, but idle-notify clients hear nothing.
pub fn unlocked(state: &mut State) {
    restart(state);
}

fn restart(state: &mut State) {
    let dark = dark(state);
    let idle = &mut state.idle;
    idle.since_activity = Instant::now();
    idle.last_input = idle.since_activity;
    idle.saver_since = idle.since_activity;
    let steps = &mut idle.steps;
    let mut changed = steps.locked_fired || steps.suspended || steps.dimming;
    steps.locked_fired = false;
    steps.suspended = false;
    steps.dimming = false;
    end_dim(state);
    if state.idle.steps.blanked {
        state.idle.steps.blanked = false;
        changed = true;
        blank(state, false);
    }
    // A saver Preview started is no idle step.
    crate::saverview::activity(state);
    if state.idle.steps.screen_off {
        state.idle.steps.screen_off = false;
        changed = true;
        set_outputs_powered(state, true);
    }
    // Input takes up a recording's hold that had run out.
    if state.recording.is_some() && inhibited(state) != state.idle.was_inhibited {
        inhibition_changed(state);
    }
    if changed || !state.idle.deadline_current {
        arm(state);
    }
    state.ping_focused();
    crate::netspeed::sync(state);
    crate::wake::activity(state, dark && !crate::saverview::running(state));
    let idle = state.idle.steps.is_idle();
    crate::power::hint(state, crate::power::Hint::Idle(idle));
}

/// The computer's own input in lock mode: its outputs come back on and its clock restarts.
fn console_activity(state: &mut State) {
    state.idle.console.since = Some(Instant::now());
    if std::mem::take(&mut state.idle.console.off) {
        power_outputs(state, console_outputs(state), true);
    }
    arm_console(state);
}

fn console_outputs(state: &State) -> Vec<Output> {
    (state.scene.outputs().iter())
        .filter(|o| crate::console::side_of(o) == crate::console::Side::Console)
        .cloned()
        .collect()
}

/// Lock mode began: the Console side's clock starts, dark if the outputs already were, and a
/// saver over every output goes, to come back on the Remote outputs alone.
pub fn lock_mode_began(state: &mut State) {
    state.idle.console.since = Some(Instant::now());
    state.idle.console.off = state.idle.steps.screen_off;
    if std::mem::take(&mut state.idle.steps.blanked) {
        blank(state, false);
    }
    arm_console(state);
    arm(state);
}

/// Lock mode ends: Console outputs its clock darkened wake on the next input of any kind.
pub fn lock_mode_ends(state: &mut State) {
    if let Some(t) = state.idle.console.timer.take() {
        state.handle.remove(t);
    }
    state.idle.console.since = None;
    if std::mem::take(&mut state.idle.console.off) {
        state.idle.steps.screen_off = true;
    }
}

/// The Console outputs go off until the computer's own input comes.
fn console_off(state: &mut State) {
    if let Some(t) = state.idle.console.timer.take() {
        state.handle.remove(t);
    }
    state.idle.console.off = true;
    power_outputs(state, console_outputs(state), false);
}

/// Whether the Console side's clock darkened its outputs.
#[cfg(test)]
pub fn console_dark(state: &State) -> bool {
    state.idle.console.off
}

fn arm_console(state: &mut State) {
    if let Some(t) = state.idle.console.timer.take() {
        state.handle.remove(t);
    }
    let after = state
        .config
        .idle_for(state.power.on_battery)
        .screen_off_after;
    let Some(since) = state.idle.console.since else {
        return;
    };
    if after == 0 || state.idle.console.off {
        return;
    }
    let left = Duration::from_secs(after.into()).saturating_sub(since.elapsed());
    let timer = Timer::from_duration(left.max(Duration::from_millis(1)));
    match state.handle.insert_source(timer, |_, _, state| {
        state.idle.console.timer = None;
        log::info!("idle: the computer's own outputs off");
        console_off(state);
        TimeoutAction::Drop
    }) {
        Ok(t) => state.idle.console.timer = Some(t),
        Err(e) => log::warn!("idle timer: {}", e.error),
    }
}

/// The machine woke from sleep or the session got the seat back. The countdown starts again, but
/// that is no activity: the outputs, the lock and idle-notify clients stay as they are until input.
pub fn resumed(state: &mut State) {
    let now = Instant::now();
    state.idle.since_activity = now;
    state.idle.saver_since = now;
    state.idle.steps.resumed();
    arm(state);
}

/// A power action's screen-off: the computer's own keys in lock mode darken the Console outputs,
/// anything else the desktop's.
pub fn screen_off_by(state: &mut State, origin: crate::lockview::Origin) {
    if origin == crate::lockview::Origin::Console && crate::console::remote_side(state) {
        console_off(state);
    } else {
        screen_off(state);
    }
}

/// Power the desktop's outputs off as the screen-off step, so the next input powers them back on.
pub fn screen_off(state: &mut State) {
    state.idle.steps.screen_off = true;
    set_outputs_powered(state, false);
    let idle = state.idle.steps.is_idle();
    crate::power::hint(state, crate::power::Hint::Idle(idle));
}

/// When activity reaches the idle-notify clients.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Notify {
    Now,
    After(Duration),
    /// The armed timer carries it.
    Armed,
}

/// Activity `since` the clients last heard (None: never), with a timer
/// `armed` or not: at once when they last heard `NOTIFY_EVERY` ago or more,
/// else from a timer when that much has passed.
fn notify_step(since: Option<Duration>, armed: bool) -> Notify {
    // An armed timer stays even once due: its expiry may already be queued
    // in this dispatch, and calloop warns about an event for a removed source.
    if armed {
        return Notify::Armed;
    }
    match since.and_then(|t| NOTIFY_EVERY.checked_sub(t)) {
        None => Notify::Now,
        Some(left) => Notify::After(left),
    }
}

fn notify_clients(state: &mut State) {
    let since = state.idle.notified_at.map(|t| t.elapsed());
    let left = match notify_step(since, state.idle.notify_timer.is_some()) {
        Notify::Armed => return,
        Notify::Now => {
            state.idle.notified_at = Some(Instant::now());
            let seat = state.seat.clone();
            state.idle.notifier.notify_activity(&seat);
            return;
        }
        Notify::After(left) => left,
    };
    let timer = Timer::from_duration(left);
    match state.handle.insert_source(timer, |_, _, state| {
        state.idle.notify_timer = None;
        state.idle.notified_at = None;
        notify_clients(state);
        TimeoutAction::Drop
    }) {
        Ok(t) => state.idle.notify_timer = Some(t),
        Err(e) => log::warn!("idle notify timer: {}", e.error),
    }
}

/// A remote-control session (`State::remote_controlled`) holds off screen-off and suspend,
/// locked or not; a remote client elsewhere or a session off the seat holds off suspend.
fn config(state: &State) -> IdleConfig {
    let mut cfg = state.config.idle_for(state.power.on_battery);
    if state.remote_controlled() {
        cfg.screen_off_after = 0;
        cfg.suspend_after = 0;
    }
    if state.power.remote_elsewhere || !crate::backend::session_active(state) {
        cfg.suspend_after = 0;
    }
    cfg
}

/// Lifts the dim once the lock it leads to is held off, or put off past the fade's start.
fn lift_early_dim(state: &mut State, elapsed_ms: u64, inhibited: bool) {
    let steps = &state.idle.steps;
    if !steps.dimming || steps.locked_fired || state.console_locked() {
        return;
    }
    let after = dim_after_ms(&config(state));
    if inhibited || after == 0 || elapsed_ms < after {
        state.idle.steps.dimming = false;
        if !state.idle.dim.is_empty() {
            end_dim(state);
            crate::wake::wait_for(state, state.scene.outputs().to_vec());
        }
        let idle = state.idle.steps.is_idle();
        crate::power::hint(state, crate::power::Hint::Idle(idle));
    }
}

pub fn arm(state: &mut State) {
    let elapsed = state.idle.since_activity.elapsed().as_millis() as u64;
    let held = inhibited(state);
    lift_early_dim(state, elapsed, held);
    let next = state
        .idle
        .steps
        .next_deadline_ms(&config(state), elapsed, saver_ms(state), held)
        .or_else(|| {
            let left = recording_hold(state).filter(|_| held)?;
            Some(left.as_millis() as u64)
        });
    if let Some(t) = state.idle.timer.take() {
        state.handle.remove(t);
    }
    if let Some(ms) = next {
        let timer = Timer::from_duration(Duration::from_millis(ms.max(1)));
        match state.handle.insert_source(timer, |_, _, state| {
            state.idle.timer = None;
            fired(state);
            TimeoutAction::Drop
        }) {
            Ok(t) => state.idle.timer = Some(t),
            Err(e) => log::warn!("idle timer: {}", e.error),
        }
    }
    state.idle.deadline_current = true;
}

/// As if no input came for `by`: backdate the last activity and run the steps now due.
#[cfg(test)]
pub fn idle_for(state: &mut State, by: Duration) {
    state.idle.since_activity -= by;
    state.idle.last_input -= by;
    fired(state);
}

fn fired(state: &mut State) {
    // An inhibitor that came earlier in this turn may hold off the step due now.
    if state.idle.inhibitors_changed {
        inhibitors_settle(state);
        arm(state);
        return;
    }
    if state.recording.is_some() {
        let held = inhibited(state);
        if held != state.idle.was_inhibited {
            return inhibition_changed(state);
        }
        if held {
            return arm(state);
        }
    }
    state.idle.deadline_current = false;
    let elapsed = state.idle.since_activity.elapsed().as_millis() as u64;
    let cfg = config(state);
    let due = |after_s: u32| after_s > 0 && elapsed >= after_s as u64 * 1000;
    let saver_due = saver_ms(state).is_some_and(|ms| ms >= cfg.blank_after as u64 * 1000);
    if cfg.blank_after > 0 && saver_due && !state.idle.steps.blanked {
        state.idle.steps.blanked = true;
        log::info!("idle for {}s: blanking", cfg.blank_after);
        blank(state, true);
    }
    let dim_after = dim_after_ms(&cfg);
    if dim_after > 0 && !state.idle.steps.dimming && elapsed >= dim_after {
        state.idle.steps.dimming = true;
        if !state.console_locked() {
            log::info!("idle for {}s: dimming", dim_after / 1000);
            start_dim(state);
        }
    }
    if due(cfg.lock_after) && !state.idle.steps.locked_fired {
        state.idle.steps.locked_fired = true;
        end_dim(state);
        if !state.desktop_locked() {
            log::info!("idle for {}s: locking", cfg.lock_after);
            crate::lockview::lock_desktop(state);
        }
    }
    if due(cfg.screen_off_after) && !state.idle.steps.screen_off {
        log::info!("idle for {}s: outputs off", cfg.screen_off_after);
        screen_off(state);
    }
    if due(cfg.suspend_after) && !state.idle.steps.suspended {
        state.idle.steps.suspended = true;
        log::info!("idle for {}s: standby", cfg.suspend_after);
        crate::power::run_action(
            state,
            crate::config::PowerAction::Standby,
            crate::lockview::Origin::Console,
        );
    }
    let idle = state.idle.steps.is_idle();
    crate::power::hint(state, crate::power::Hint::Idle(idle));
    arm(state);
}

pub fn config_changed(state: &mut State) {
    arm(state);
    arm_console(state);
    crate::nightlight::update(state);
}

/// An output that joins while its side's screens are off goes dark with them, before its first
/// frame, until the next input.
pub fn output_added(state: &mut State, output: &Output) {
    let off = if crate::console::on_desk(state, output) {
        state.idle.steps.screen_off
    } else {
        state.idle.console.off
    };
    if off {
        power_outputs(state, vec![output.clone()], false);
    }
}

pub fn outputs_changed(state: &mut State) {
    let live: Vec<Output> = state.scene.outputs().to_vec();
    state.idle.powered_off.retain(|o| live.contains(o));
    refit_dim(state);
    crate::saverview::outputs_changed(state);
    crate::nightlight::outputs_changed(state);
    crate::power::outputs_changed(state);
    crate::wake::outputs_changed(state);
}

/// The grey the desktop dims to before the lock. Scene rects take
/// premultiplied colour, so a partly faded rect is `DIM_GREY * t` at
/// alpha `t`.
const DIM_GREY: f32 = 0.5;

fn start_dim(state: &mut State) {
    end_dim(state);
    state.idle.dim_since = Instant::now();
    state.idle.dim = cover_outputs(state, dim_color(0.0));
    state.animate(crate::animclock::Anim::IdleDim);
    state.redraw_all();
}

/// One frame of the dim; whether it still darkens.
pub fn dim_step(state: &mut State, now: Instant) -> bool {
    if state.idle.dim.is_empty() {
        return false;
    }
    let t = dim_progress(state, now);
    for &r in &state.idle.dim {
        state.scene.rect_set_color(r, dim_color(t));
    }
    state.redraw_all();
    t < 1.0
}

/// Re-cover the outputs after a layout change while dimming: the rects are
/// rebuilt at the fade's current shade, so the clock keeps running. No-op
/// when nothing is dimming.
fn refit_dim(state: &mut State) {
    if state.idle.dim.is_empty() {
        return;
    }
    for r in std::mem::take(&mut state.idle.dim) {
        state.scene.destroy(r);
    }
    let t = dim_progress(state, Instant::now());
    state.idle.dim = cover_outputs(state, dim_color(t));
    state.redraw_all();
}

fn cover_outputs(state: &mut State, color: [f32; 4]) -> Vec<RectId> {
    let outputs: Vec<Output> = state.scene.outputs().to_vec();
    let mut rects = Vec::new();
    for o in &outputs {
        let b = state.layout_box(Some(o));
        if b.width <= 0 {
            continue;
        }
        let r = state
            .scene
            .rect_create(state.layers.lock, (b.width, b.height), color);
        state.scene.set_position(r, b.x, b.y);
        rects.push(r);
    }
    rects
}

fn dim_progress(state: &State, now: Instant) -> f32 {
    let fade_ms = config(state).lock_fade as f32 * 1000.0;
    let elapsed = now
        .saturating_duration_since(state.idle.dim_since)
        .as_millis() as f32;
    (elapsed / fade_ms.max(1.0)).min(1.0)
}

fn dim_color(t: f32) -> [f32; 4] {
    let g = DIM_GREY * t;
    [g, g, g, t]
}

pub fn end_dim(state: &mut State) {
    if state.idle.dim.is_empty() {
        return;
    }
    for r in std::mem::take(&mut state.idle.dim) {
        state.scene.destroy(r);
    }
    state.redraw_all();
}

/// The screen saver step: `[screensaver] name` over every output, above
/// the lock screen, so a locked session shows it too (Photos as Blank),
/// until the next input (`saverview`).
fn blank(state: &mut State, on: bool) {
    if on {
        let kind = state.config.screensaver.kind;
        crate::saverview::start(state, kind);
    } else {
        crate::saverview::stop(state);
    }
}

fn set_output_powered(state: &mut State, output: &Output, on: bool) {
    if crate::backend::output_power(state, output) == Some(on) {
        return;
    }
    if !on {
        crate::wake::output_off(state, output);
    }
    if !crate::backend::set_output_power(state, output, on) {
        log::warn!(
            "could not set {} power {}",
            output.name(),
            if on { "on" } else { "off" }
        );
        return;
    }
    if on {
        crate::netspeed::sync(state);
        crate::nightlight::output_on(state, output);
        if state
            .dialogs
            .views
            .last()
            .is_some_and(|v| &v.output == output)
        {
            state.redraw_top_dialog();
        }
    }
}

/// Switch the desktop's outputs (`console::on_desk`) off (or back on) for the idle timer. Only
/// the outputs the timer itself switched off come back on: an output a client switched off
/// must not light up on the next keystroke.
pub fn set_outputs_powered(state: &mut State, on: bool) {
    let outputs: Vec<Output> = (state.scene.outputs().iter())
        .filter(|o| crate::console::on_desk(state, o))
        .cloned()
        .collect();
    power_outputs(state, outputs, on);
}

fn power_outputs(state: &mut State, outputs: Vec<Output>, on: bool) {
    let pairs: Vec<(bool, bool)> = outputs
        .iter()
        .map(|o| {
            (
                crate::backend::output_power(state, o).unwrap_or(false),
                state.idle.powered_off.contains(o),
            )
        })
        .collect();
    let targets: Vec<Output> = power_targets(&pairs, on)
        .into_iter()
        .map(|i| outputs[i].clone())
        .collect();
    if on {
        state.idle.powered_off.retain(|o| !outputs.contains(o));
    } else {
        // `targets` holds only outputs that were on: one switched off earlier stays recorded.
        for o in &targets {
            if !state.idle.powered_off.contains(o) {
                state.idle.powered_off.push(o.clone());
            }
        }
    }
    for o in &targets {
        set_output_powered(state, o, on);
    }
    OutputPowerState::refresh(state);
}

impl IdleNotifierHandler for State {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.idle.notifier
    }
}

impl IdleInhibitHandler for State {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle.inhibitors_changed = true;
        if let Some((count, _)) = self.idle.inhibitors.get_mut(&surface) {
            *count += 1;
            return;
        }
        let hook = add_destruction_hook(&surface, |state: &mut State, surface| {
            state.idle.inhibitors.remove(surface);
            state.idle.inhibitors_changed = true;
        });
        self.idle.inhibitors.insert(surface, (1, hook));
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        let Some((count, _)) = self.idle.inhibitors.get_mut(&surface) else {
            return;
        };
        *count -= 1;
        if *count == 0
            && let Some((_, hook)) = self.idle.inhibitors.remove(&surface)
        {
            remove_destruction_hook(&surface, &hook);
        }
        self.idle.inhibitors_changed = true;
    }
}

impl OutputPowerHandler for State {
    fn output_power_state(&mut self) -> &mut OutputPowerState {
        &mut self.idle.output_power
    }

    fn output_power(&mut self, output: &Output) -> Option<bool> {
        crate::backend::output_power(self, output)
    }

    fn set_output_power(&mut self, output: &Output, on: bool) {
        let was = crate::backend::output_power(self, output);
        // Recorded first: switching it off can end a wait and re-arm the prompts.
        if !on && was == Some(true) {
            crate::wake::client_off(self, output);
        }
        set_output_powered(self, output, on);
        if !on && was == Some(true) {
            crate::wake::show_prompts(self);
        }
        if on && was == Some(false) {
            crate::wake::client_on(self, output);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dim_darkens_on_the_outputs_frames_over_lock_fade() {
        let mut config = crate::config::Config::default();
        config.idle.lock_fade = 2;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        start_dim(&mut h.state);
        let start = h.state.idle.dim_since;
        let shade = |h: &crate::harness::Harness| h.state.scene.rect_color(h.state.idle.dim[0]);
        crate::animclock::step(&mut h.state, start + Duration::from_secs(1));
        assert_eq!(shade(&h), Some(dim_color(0.5)), "half way, half dimmed");
        crate::animclock::assert_steps_until(
            &mut h.state,
            crate::animclock::Anim::IdleDim,
            &["TEST-1"],
            start + Duration::from_secs(1),
            start + Duration::from_secs(2),
        );
        assert_eq!(shade(&h), Some(dim_color(1.0)), "fully dimmed at its end");
    }

    #[test]
    fn activity_reaches_the_clients_at_most_every_notify_interval() {
        assert_eq!(notify_step(None, false), Notify::Now, "first activity");
        assert_eq!(
            notify_step(Some(Duration::from_millis(20)), false),
            Notify::After(Duration::from_millis(30))
        );
        assert_eq!(
            notify_step(Some(Duration::from_millis(80)), false),
            Notify::Now
        );
    }

    #[test]
    fn activity_with_a_timer_armed_leaves_it_to_the_timer_even_once_due() {
        assert_eq!(
            notify_step(Some(Duration::from_millis(20)), true),
            Notify::Armed
        );
        assert_eq!(
            notify_step(Some(Duration::from_millis(80)), true),
            Notify::Armed
        );
    }

    fn cfg(lock: u32, off: u32) -> IdleConfig {
        IdleConfig {
            lock_after: lock,
            screen_off_after: off,
            lock_fade: 0,
            blank_after: 0,
            suspend_after: 0,
        }
    }

    #[test]
    fn suspend_step_is_pending_like_the_others() {
        let c = IdleConfig {
            suspend_after: 30,
            ..cfg(0, 0)
        };
        assert_eq!(
            Steps::default().next_deadline_ms(&c, 1000, Some(1000), false),
            Some(29_000)
        );
        assert_eq!(
            Steps {
                suspended: true,
                ..Steps::default()
            }
            .next_deadline_ms(&c, 1000, Some(1000), false),
            None
        );
        let mut woke = Steps {
            suspended: true,
            locked_fired: true,
            ..Steps::default()
        };
        woke.resumed();
        assert_eq!(
            woke.next_deadline_ms(&c, 0, Some(0), false),
            Some(30_000),
            "a wake makes standby pending again, a full timeout away"
        );
        assert!(woke.locked_fired, "a wake leaves the lock step as it was");
    }

    #[test]
    fn dim_step_precedes_the_lock_by_lock_fade() {
        let c = IdleConfig {
            lock_fade: 5,
            ..cfg(60, 0)
        };
        assert_eq!(dim_after_ms(&c), 55_000);
        assert_eq!(
            Steps::default().next_deadline_ms(&c, 1000, Some(1000), false),
            Some(54_000)
        );
        assert_eq!(
            Steps {
                dimming: true,
                ..Steps::default()
            }
            .next_deadline_ms(&c, 56_000, Some(56_000), false),
            Some(4_000)
        );
        assert_eq!(
            dim_after_ms(&IdleConfig {
                lock_fade: 5,
                ..cfg(0, 0)
            }),
            0
        );
        assert_eq!(
            dim_after_ms(&IdleConfig {
                lock_fade: 90,
                ..cfg(60, 0)
            }),
            1
        );
    }

    #[test]
    fn earliest_pending_deadline_wins() {
        assert_eq!(
            Steps::default().next_deadline_ms(&cfg(600, 900), 0, Some(0), false),
            Some(600_000)
        );
        assert_eq!(
            Steps::default().next_deadline_ms(&cfg(600, 900), 100_000, Some(100_000), false),
            Some(500_000)
        );
        assert_eq!(
            Steps::default().next_deadline_ms(&cfg(600, 30), 0, Some(0), false),
            Some(30_000)
        );
    }

    #[test]
    fn fired_deadlines_drop_out() {
        assert_eq!(
            Steps {
                locked_fired: true,
                ..Steps::default()
            }
            .next_deadline_ms(&cfg(600, 900), 600_000, Some(600_000), false),
            Some(300_000)
        );
        assert_eq!(
            Steps {
                locked_fired: true,
                screen_off: true,
                ..Steps::default()
            }
            .next_deadline_ms(&cfg(600, 900), 900_000, Some(900_000), false),
            None
        );
        assert_eq!(
            Steps::default().next_deadline_ms(&cfg(600, 900), 700_000, Some(700_000), false),
            Some(0)
        );
        assert_eq!(
            Steps::default().next_deadline_ms(&cfg(600, 900), 1_000_000, Some(1_000_000), false),
            Some(0)
        );
        assert_eq!(
            Steps {
                screen_off: true,
                ..Steps::default()
            }
            .next_deadline_ms(&cfg(600, 30), 30_000, Some(30_000), false),
            Some(570_000)
        );
    }

    #[test]
    fn waking_only_touches_what_the_timer_switched_off() {
        let live = [(true, false), (false, false), (true, false)];
        assert_eq!(power_targets(&live, false), vec![0, 2]);
        let asleep = [(false, true), (false, false), (false, true)];
        assert_eq!(power_targets(&asleep, true), vec![0, 2]);
        let partly_awake = [(true, true), (false, false), (false, true)];
        assert_eq!(power_targets(&partly_awake, true), vec![2]);
        let never_slept = [(false, false), (false, false)];
        assert!(power_targets(&never_slept, true).is_empty());
    }

    #[test]
    fn any_fired_step_is_idle() {
        let mut s = Steps::default();
        assert!(!s.is_idle());
        s.screen_off = true;
        assert!(s.is_idle());
        s.screen_off = false;
        s.blanked = true;
        assert!(s.is_idle());
    }

    #[test]
    fn a_held_saver_leaves_the_lock_and_screen_off_on_their_timeouts() {
        let c = IdleConfig {
            blank_after: 60,
            ..cfg(600, 900)
        };
        assert_eq!(
            Steps::default().next_deadline_ms(&c, 100_000, None, false),
            Some(500_000)
        );
        assert_eq!(
            Steps::default().next_deadline_ms(&c, 100_000, Some(100_000), false),
            Some(0)
        );
    }

    #[test]
    fn the_saver_counts_from_the_end_of_its_hold() {
        let c = IdleConfig {
            blank_after: 60,
            ..cfg(600, 900)
        };
        assert_eq!(
            Steps::default().next_deadline_ms(&c, 300_000, Some(10_000), false),
            Some(50_000)
        );
    }

    #[test]
    fn zero_disables_and_inhibit_pauses() {
        assert_eq!(
            Steps::default().next_deadline_ms(&cfg(0, 900), 0, Some(0), false),
            Some(900_000)
        );
        assert_eq!(
            Steps::default().next_deadline_ms(&cfg(600, 0), 0, Some(0), false),
            Some(600_000)
        );
        assert_eq!(
            Steps::default().next_deadline_ms(&cfg(0, 0), 0, Some(0), false),
            None
        );
        assert_eq!(
            Steps::default().next_deadline_ms(&cfg(600, 900), 0, Some(0), true),
            None
        );
    }

    #[test]
    fn an_inhibitor_counts_only_on_a_surface_that_shows() {
        use wayland_client::Proxy;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let bare = h.bare_surface_drawn(&mut c, 10, 10);
        assert!(
            !shows(&h.state, &bare),
            "a surface with no role shows nowhere"
        );
        let flyout = h.map_flyout(&mut c);
        let flyout = c
            .server
            .object_from_protocol_id(&h.state.dh, flyout.id().protocol_id())
            .expect("the flyout on the compositor's side");
        assert!(shows(&h.state, &flyout), "a mapped layer surface shows");
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let menu = h.map_popup(&mut c, t, 100, 80);
        let menu = c
            .server
            .object_from_protocol_id(&h.state.dh, menu.surface.id().protocol_id())
            .expect("the popup on the compositor's side");
        assert!(shows(&h.state, &menu), "a popup on a shown window shows");
    }

    #[test]
    fn a_full_screen_windows_inhibitor_rests_while_its_tab_is_hidden_or_it_is_minimized() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let [t, u] = ["a", "b"].map(|id| h.map_toplevel(&mut c, id, 300, 200));
        h.state.join_tabs(u.id, t.id, 1, false);
        h.state.select_tab(t.id);
        h.state.set_fullscreen(t.id, true);
        h.roundtrip(&mut c);
        let surface = h.state.win(t.id).unwrap().wl_surface().clone();
        h.state.inhibit(surface);
        inhibition_changed(&mut h.state);
        let stands = |h: &crate::harness::Harness| {
            let full = h.state.win(t.id).is_some_and(|w| w.fullscreen);
            (full, h.state.idle.was_inhibited)
        };
        assert_eq!(stands(&h), (true, true));
        h.state.select_tab(u.id);
        h.roundtrip(&mut c);
        assert_eq!(stands(&h), (false, false), "hidden");
        h.state.select_tab(t.id);
        h.roundtrip(&mut c);
        assert_eq!(stands(&h), (true, true), "shown again");
        h.state.set_minimized(t.id, true);
        h.roundtrip(&mut c);
        assert_eq!(stands(&h), (true, false), "minimized");
    }

    #[test]
    fn ten_thousand_inhibitors_scan_once_per_turn() {
        use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let bare = h.bare_client_surface(&mut c);
        let manager: ZwpIdleInhibitManagerV1 = c.bind("zwp_idle_inhibit_manager_v1", 1);
        h.roundtrip(&mut c);
        const ROUNDS: u64 = 20;
        // `Harness::roundtrip` turns the loop four times.
        const TURNS: u64 = ROUNDS * 4;

        SHOWS_CALLS.set(0);
        let mut inhibitors = Vec::new();
        for _ in 0..ROUNDS {
            for _ in 0..500 {
                inhibitors.push(manager.create_inhibitor(&bare, &c.qh(), ()));
            }
            h.roundtrip(&mut c);
        }
        let calls = SHOWS_CALLS.replace(0);
        assert!(
            calls <= TURNS,
            "10000 inhibitors on one surface look at it at most once a turn, not {calls} times"
        );
        assert_eq!(h.state.idle.inhibitors.len(), 1, "one entry per surface");
        assert!(
            !h.state.idle.was_inhibited,
            "inhibitors on a surface with no role hold nothing"
        );

        for chunk in inhibitors.chunks(500) {
            for i in chunk {
                i.destroy();
            }
            h.roundtrip(&mut c);
        }
        let calls = SHOWS_CALLS.get();
        assert!(
            calls <= TURNS,
            "destroying 10000 inhibitors looks at the surface at most once a turn, not {calls} times"
        );
        assert!(
            h.state.idle.inhibitors.is_empty(),
            "the last one removes the entry"
        );

        let flyout = h.map_flyout(&mut c);
        let held = manager.create_inhibitor(&flyout, &c.qh(), ());
        h.roundtrip(&mut c);
        assert!(
            h.state.idle.was_inhibited,
            "an inhibitor on a mapped layer surface holds the idle timer off"
        );
        held.destroy();
        h.roundtrip(&mut c);
        assert!(
            !h.state.idle.was_inhibited,
            "the idle timer runs again once its inhibitor goes"
        );
    }

    #[test]
    fn a_destroyed_surface_drops_its_live_inhibitors() {
        use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let bare = h.bare_client_surface(&mut c);
        let manager: ZwpIdleInhibitManagerV1 = c.bind("zwp_idle_inhibit_manager_v1", 1);
        let _held: Vec<_> = (0..3)
            .map(|_| manager.create_inhibitor(&bare, &c.qh(), ()))
            .collect();
        h.roundtrip(&mut c);
        assert_eq!(h.state.idle.inhibitors.len(), 1);
        bare.destroy();
        h.roundtrip(&mut c);
        assert!(
            h.state.idle.inhibitors.is_empty(),
            "the surface's entry goes with it"
        );
        assert!(!h.state.idle.inhibitors_changed, "the turn applied it");
        assert!(!h.state.idle.was_inhibited);
    }

    #[test]
    fn a_step_due_in_the_turn_an_inhibitor_comes_waits_for_it() {
        use wayland_client::Proxy;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.idle.screen_off_after = 60;
        let mut c = h.connect();
        let flyout = h.map_flyout(&mut c);
        let flyout = c
            .server
            .object_from_protocol_id(&h.state.dh, flyout.id().protocol_id())
            .expect("the flyout on the compositor's side");
        IdleInhibitHandler::inhibit(&mut h.state, flyout);
        idle_for(&mut h.state, Duration::from_secs(61));
        assert!(
            !h.state.idle.steps.screen_off,
            "the inhibitor holds the outputs on"
        );
        assert!(h.state.idle.was_inhibited);
    }

    mod notify {
        use crate::harness::{Harness, TestClient};
        use smithay::wayland::idle_notify::MAX_NOTIFICATIONS_PER_CLIENT;
        use wayland_client::Proxy;
        use wayland_client::protocol::wl_seat::WlSeat;
        use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

        /// The interface of the protocol error `c` caused, once the compositor read it.
        fn error_of(h: &mut Harness, c: &mut TestClient, on: &impl Proxy) -> Option<String> {
            c.queue.flush().expect("client flush");
            h.dispatch();
            if let Some(guard) = c.queue.prepare_read() {
                let _ = guard.read();
            }
            let _ = c.queue.dispatch_pending(&mut c.side);
            let backend = on.backend().upgrade()?;
            let error = wayland_client::Connection::from_backend(backend).protocol_error()?;
            Some(error.object_interface)
        }

        #[test]
        fn idle_notifications_past_the_cap_are_refused() {
            let mut h = Harness::new();
            let mut c = h.connect();
            let notifier: ExtIdleNotifierV1 = c.bind("ext_idle_notifier_v1", 2);
            let _held: Vec<_> = (0..MAX_NOTIFICATIONS_PER_CLIENT)
                .map(|_| notifier.get_idle_notification(60_000, c.seat(), &c.qh(), ()))
                .collect();
            assert_eq!(error_of(&mut h, &mut c, &notifier), None);
            let _more: Vec<_> = (0..1000)
                .map(|_| notifier.get_input_idle_notification(60_000, c.seat(), &c.qh(), ()))
                .collect();
            assert_eq!(
                error_of(&mut h, &mut c, &notifier).as_deref(),
                Some("ext_idle_notifier_v1"),
                "one past {MAX_NOTIFICATIONS_PER_CLIENT} is a protocol error"
            );
        }

        #[test]
        fn notifications_on_a_released_seat_still_count_toward_the_cap() {
            let mut h = Harness::new();
            let mut c = h.connect();
            let notifier: ExtIdleNotifierV1 = c.bind("ext_idle_notifier_v1", 2);
            let first: WlSeat = c.bind("wl_seat", 7);
            let mut held: Vec<_> = (0..MAX_NOTIFICATIONS_PER_CLIENT)
                .map(|_| notifier.get_idle_notification(60_000, &first, &c.qh(), ()))
                .collect();
            first.release();
            held.pop().expect("a notification").destroy();
            assert_eq!(error_of(&mut h, &mut c, &notifier), None);
            let second: WlSeat = c.bind("wl_seat", 7);
            let _more: Vec<_> = (0..2)
                .map(|_| notifier.get_idle_notification(60_000, &second, &c.qh(), ()))
                .collect();
            assert_eq!(
                error_of(&mut h, &mut c, &notifier).as_deref(),
                Some("ext_idle_notifier_v1"),
                "the {} left on the released seat plus 2 pass {MAX_NOTIFICATIONS_PER_CLIENT}",
                MAX_NOTIFICATIONS_PER_CLIENT - 1
            );
        }

        #[test]
        fn a_sandboxed_client_is_not_offered_the_idle_notifier() {
            let mut h = Harness::new();
            let mut host = h.connect();
            h.roundtrip(&mut host);
            assert!(host.offered("ext_idle_notifier_v1"));
            let mut boxed = h.connect_sandboxed();
            h.roundtrip(&mut boxed);
            assert!(!boxed.offered("ext_idle_notifier_v1"));
        }

        #[test]
        fn a_notification_idles_its_timeout_after_the_last_input_and_input_resumes_it() {
            let mut h = Harness::new();
            let mut c = h.connect();
            let notifier: ExtIdleNotifierV1 = c.bind("ext_idle_notifier_v1", 2);
            let _n = notifier.get_idle_notification(200, c.seat(), &c.qh(), ());
            h.roundtrip(&mut c);
            let seat = h.state.seat.clone();
            h.run_for(150);
            h.state.idle.notifier.notify_activity(&seat);
            h.run_for(150);
            h.roundtrip(&mut c);
            assert!(
                c.side.idle.is_empty(),
                "150 ms after the input, still active"
            );
            h.run_for(100);
            h.roundtrip(&mut c);
            assert_eq!(c.side.idle, [true], "idle 200 ms after the input");
            h.state.idle.notifier.notify_activity(&seat);
            h.roundtrip(&mut c);
            assert_eq!(c.side.idle, [true, false], "input resumes it");
            h.run_for(250);
            h.roundtrip(&mut c);
            assert_eq!(c.side.idle, [true, false, true], "and counts down again");
        }
    }

    mod remote {
        use crate::config::Config;
        use crate::eis::Kind;
        use crate::harness::Harness;

        /// As if no input came for `ms`: the last activity backdated, the idle timer armed
        /// again and the loop turned until a timer due now fires.
        fn idle(h: &mut Harness, ms: u64) {
            h.state.idle.since_activity -= std::time::Duration::from_millis(ms);
            crate::idle::arm(&mut h.state);
            h.run_for(50);
        }

        fn laptop(lock_after: u32) -> Harness {
            let mut config = Config::default();
            config.idle.lock_after = lock_after;
            config.idle.screen_off_after = 2;
            config.idle.suspend_after = 3;
            config.idle.blank_after = 0;
            config.idle.lock_fade = 0;
            config.power.standby = String::new();
            let mut h = Harness::with_config(config);
            h.output("eDP-1", 800, 600);
            h
        }

        #[test]
        fn a_remote_sender_holds_screen_off_and_suspend() {
            let mut h = laptop(0);
            let peer = h.ei_remote_session();
            crate::idle::setup(&mut h.state);
            idle(&mut h, 5000);
            assert!(!h.state.idle.steps.screen_off, "the outputs stay powered");
            assert!(!h.state.idle.steps.suspended, "no standby");

            crate::lockview::lock(&mut h.state);
            crate::idle::notify_activity(&mut h.state);
            idle(&mut h, 5000);
            assert!(
                !h.state.idle.steps.screen_off,
                "locked, the outputs stay powered"
            );
            assert!(!h.state.idle.steps.suspended, "locked, no standby");

            h.ei_close(peer);
            h.run_for(100);
            assert!(
                h.state.idle.steps.screen_off,
                "the outputs go off once the sender is gone"
            );
            assert!(
                h.state.idle.steps.suspended,
                "standby once the sender is gone"
            );
        }

        #[test]
        fn an_inactive_session_never_suspends_on_idle() {
            let mut h = laptop(0);
            crate::idle::setup(&mut h.state);
            crate::backend::pause_session(&mut h.state);
            idle(&mut h, 3500);
            assert!(!h.state.idle.steps.suspended, "no standby off the seat");
        }

        #[test]
        fn a_return_to_the_seat_restarts_the_idle_countdown() {
            let mut h = laptop(0);
            crate::idle::setup(&mut h.state);
            crate::backend::pause_session(&mut h.state);
            idle(&mut h, 3500);
            crate::backend::activate_session(&mut h.state);
            crate::idle::config_changed(&mut h.state);
            h.run_for(100);
            assert!(
                !h.state.idle.steps.suspended,
                "no standby right after the return"
            );
            idle(&mut h, 3000);
            assert!(h.state.idle.steps.suspended, "standby 3 s after the return");
        }

        #[test]
        fn a_remote_client_elsewhere_holds_off_suspend_like_remote_control() {
            let mut h = laptop(0);
            crate::power::remote_elsewhere_changed(&mut h.state, true);
            crate::idle::setup(&mut h.state);
            idle(&mut h, 3500);
            assert!(
                h.state.idle.steps.screen_off,
                "this console's outputs go off"
            );
            assert!(!h.state.idle.steps.suspended, "no standby");

            crate::power::remote_elsewhere_changed(&mut h.state, false);
            h.run_for(100);
            assert!(
                h.state.idle.steps.suspended,
                "standby once the client is gone"
            );
        }

        #[test]
        fn a_remote_session_starting_wakes_the_outputs() {
            let mut h = laptop(0);
            crate::idle::setup(&mut h.state);
            idle(&mut h, 2500);
            assert!(h.state.idle.steps.screen_off, "the outputs go off at 2 s");
            assert!(!h.state.idle.steps.suspended, "no standby before 3 s");

            let _peer = h.ei_remote_session();
            assert!(
                !h.state.idle.steps.screen_off,
                "the outputs come back on as the session starts"
            );
            idle(&mut h, 5000);
            assert!(!h.state.idle.steps.screen_off, "the outputs stay powered");
            assert!(!h.state.idle.steps.suspended, "no standby");
        }

        #[test]
        fn a_sender_other_than_the_remote_desktop_server_holds_nothing() {
            let mut h = laptop(0);
            let _peer = h.ei_keyboard(Kind::Sender);
            crate::idle::setup(&mut h.state);
            idle(&mut h, 5000);
            assert!(h.state.idle.steps.screen_off, "the outputs go off");
            assert!(h.state.idle.steps.suspended, "standby");
        }

        #[test]
        fn a_remote_sender_does_not_hold_the_lock() {
            let mut h = laptop(2);
            let _peer = h.ei_remote_session();
            crate::idle::setup(&mut h.state);
            idle(&mut h, 3000);
            assert!(h.state.console_locked());
        }
    }

    mod unlock {
        use std::time::Duration;

        use smithay::backend::input::InputTime;

        use crate::compositor::State;
        use crate::config::Config;
        use crate::harness::Harness;
        use crate::inputproto::InputSource;

        fn locks_after_a_minute(blank_after: u32, screen_off_after: u32) -> Harness {
            let mut config = Config::default();
            config.idle.lock_after = 60;
            config.idle.blank_after = blank_after;
            config.idle.screen_off_after = screen_off_after;
            config.idle.suspend_after = 0;
            config.idle.lock_fade = 0;
            config.screensaver.kind = reprisekit::saver::Kind::Blank;
            let mut h = Harness::with_config(config);
            h.output("eDP-1", 800, 600);
            crate::idle::setup(&mut h.state);
            h
        }

        fn idle(h: &mut Harness, secs: u64) {
            h.state.idle.saver_since -= Duration::from_secs(secs);
            crate::idle::idle_for(&mut h.state, Duration::from_secs(secs));
        }

        #[test]
        fn the_idle_lock_returns_after_an_unlock_without_input() {
            let mut h = locks_after_a_minute(0, 0);
            idle(&mut h, 61);
            assert!(h.state.console_locked(), "locked after 61 s idle");
            crate::lockview::unlock(&mut h.state);
            assert!(!h.state.console_locked());
            idle(&mut h, 30);
            assert!(
                !h.state.console_locked(),
                "the clock restarts at the unlock"
            );
            idle(&mut h, 31);
            assert!(
                h.state.console_locked(),
                "locked again 61 s after the unlock"
            );
        }

        fn record(h: &mut Harness) {
            let output = h.state.scene.outputs()[0].clone();
            h.state.recording = Some(crate::screenrecord::Recording::running(
                crate::screenrecord::Target { output, area: None },
            ));
            crate::idle::inhibition_changed(&mut h.state);
        }

        #[test]
        fn a_recording_holds_off_the_saver_and_the_lock_until_it_stops() {
            let mut h = locks_after_a_minute(30, 90);
            record(&mut h);
            idle(&mut h, 600);
            assert!(!h.state.idle.steps.is_idle());
            assert!(!h.state.console_locked());
            h.state.stop_recording();
            idle(&mut h, 29);
            assert!(!h.state.idle.steps.is_idle(), "counted from the stop");
            idle(&mut h, 32);
            assert!(h.state.console_locked());
        }

        #[test]
        fn a_lock_asked_for_by_hand_locks_during_a_recording() {
            let mut h = locks_after_a_minute(0, 0);
            record(&mut h);
            crate::lockview::lock_desktop(&mut h.state);
            assert!(h.state.console_locked());
        }

        #[test]
        fn a_recording_left_running_holds_for_two_hours_past_the_last_input() {
            const HOUR: u64 = 60 * 60;
            let mut h = locks_after_a_minute(0, 0);
            record(&mut h);
            idle(&mut h, HOUR);
            crate::idle::notify_activity(&mut h.state);
            idle(&mut h, 2 * HOUR - 1);
            assert!(h.state.idle.was_inhibited, "input starts the hold again");
            assert!(h.state.idle.timer.is_some(), "a timer waits for its end");
            idle(&mut h, 1);
            assert!(!h.state.idle.was_inhibited);
            assert!(!h.state.console_locked(), "lock_after counts from here");
            idle(&mut h, 61);
            assert!(h.state.console_locked());
        }

        #[test]
        fn input_after_a_recordings_hold_ran_out_starts_it_again() {
            let mut h = locks_after_a_minute(0, 0);
            record(&mut h);
            idle(&mut h, 2 * 60 * 60);
            assert!(!h.state.idle.was_inhibited);
            crate::idle::notify_activity(&mut h.state);
            assert!(h.state.idle.was_inhibited);
        }

        #[test]
        fn an_unlock_without_input_wakes_the_screen() {
            let mut h = locks_after_a_minute(30, 90);
            let out = h.state.scene.outputs()[0].clone();
            h.state.test_power.push((out.clone(), true));
            idle(&mut h, 91);
            assert!(h.state.console_locked());
            assert!(crate::saverview::running(&h.state), "the saver runs");
            assert_eq!(
                crate::backend::output_power(&h.state, &out),
                Some(false),
                "the output is off"
            );
            crate::lockview::unlock(&mut h.state);
            assert!(!crate::saverview::running(&h.state), "the saver stops");
            assert!(!h.state.idle.steps.screen_off);
            assert_eq!(
                crate::backend::output_power(&h.state, &out),
                Some(true),
                "the output is on"
            );
            assert!(!h.state.idle.steps.is_idle(), "no idle step stays fired");
        }

        const POWER: u32 = 116 + 8;
        const SLEEP: u32 = 142 + 8;

        fn key(h: &mut Harness, code: u32, pressed: bool) {
            h.from(InputSource::Physical, |s| {
                crate::idle::key_activity(s, code.into(), pressed);
                s.handle_key(code.into(), pressed, InputTime::now());
            });
        }

        fn key_toggles(h: &mut Harness, code: u32, out: &smithay::output::Output) {
            let on = |h: &Harness| crate::backend::output_power(&h.state, out).unwrap();
            assert!(on(h));
            for lit in [false, true, false] {
                for pressed in [true, false] {
                    key(h, code, pressed);
                    assert_eq!(on(h), lit, "pressed: {pressed}");
                }
            }
            h.from(InputSource::Physical, crate::idle::notify_activity);
            assert!(on(h), "the pointer lights it");
            key(h, code, true);
            h.from(InputSource::Physical, |s| {
                crate::idle::key_activity(s, 38u32.into(), true);
            });
            assert!(on(h), "another key lights it with the button held");
            key(h, code, false);
            assert!(on(h));
        }

        fn screen_off_keys() -> Config {
            let mut config = Config::default();
            config.power.power_button = crate::config::PowerAction::ScreenOff;
            config.power.sleep_button = crate::config::PowerAction::ScreenOff;
            config
        }

        #[test]
        fn the_power_or_sleep_key_turns_the_screens_off_until_its_next_press() {
            for (code, locked, saver) in [
                (POWER, false, false),
                (POWER, false, true),
                (POWER, true, false),
                (POWER, true, true),
                (SLEEP, true, true),
            ] {
                let mut h = Harness::with_config(screen_off_keys());
                let out = h.output("eDP-1", 800, 600);
                h.state.test_power.push((out.clone(), true));
                if locked {
                    crate::lockview::lock(&mut h.state);
                }
                if saver {
                    crate::saverview::start(&mut h.state, reprisekit::saver::Kind::Blank);
                    key(&mut h, code, true);
                    key(&mut h, code, false);
                    assert!(!crate::saverview::running(&h.state));
                }
                key_toggles(&mut h, code, &out);
            }
        }

        #[test]
        fn in_lock_mode_the_power_key_turns_the_computers_screen_off_until_its_next_press() {
            let (mut h, _portal, _lock) =
                crate::console::tests::in_lock_mode_with(screen_off_keys());
            let out = h.state.scene.outputs()[0].clone();
            assert_eq!(out.name(), "eDP-1");
            h.state.test_power.push((out.clone(), true));
            key_toggles(&mut h, POWER, &out);
        }

        #[test]
        fn a_remote_power_keys_release_leaves_the_screens_off() {
            let mut h = Harness::with_config(screen_off_keys());
            h.output("eDP-1", 800, 600);
            let keys = h.state.keys_create(None);
            h.state.keys_key(keys, 116, true);
            h.state.keys_key(keys, 116, false);
            assert!(h.state.idle.steps.screen_off);
        }

        #[test]
        fn a_screen_off_asked_for_twice_still_ends_with_the_next_input() {
            let mut h = locks_after_a_minute(0, 90);
            let out = h.state.scene.outputs()[0].clone();
            h.state.test_power.push((out.clone(), true));
            crate::idle::screen_off(&mut h.state);
            crate::idle::screen_off(&mut h.state);
            assert_eq!(crate::backend::output_power(&h.state, &out), Some(false));
            crate::idle::notify_activity(&mut h.state);
            assert_eq!(crate::backend::output_power(&h.state, &out), Some(true));
        }

        #[test]
        fn in_lock_mode_a_screen_off_asked_for_twice_still_ends_with_the_consoles_input() {
            let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
            let out = h.state.scene.outputs()[0].clone();
            assert_eq!(out.name(), "eDP-1");
            h.state.test_power.push((out.clone(), true));
            crate::idle::console_off(&mut h.state);
            crate::idle::console_off(&mut h.state);
            assert_eq!(crate::backend::output_power(&h.state, &out), Some(false));
            h.from(InputSource::Physical, crate::idle::notify_activity);
            assert_eq!(crate::backend::output_power(&h.state, &out), Some(true));
        }

        /// `DP-1` drops its link and comes back after `off` darkened the screens; its power then,
        /// and after an input from the computer.
        fn replugged_under(h: &mut Harness, off: fn(&mut State)) -> [Option<bool>; 2] {
            let dp = h.head("DP-1", 1920, 1080);
            h.state.test_power.push((dp.clone(), true));
            h.state.set_in_layout(&dp, false);
            h.dispatch();
            off(&mut h.state);
            h.state.set_in_layout(&dp, true);
            assert!(h.state.scene.outputs().contains(&dp));
            h.dispatch();
            let returned = crate::backend::output_power(&h.state, &dp);
            h.from(InputSource::Physical, crate::idle::notify_activity);
            [returned, crate::backend::output_power(&h.state, &dp)]
        }

        #[test]
        fn a_monitor_that_returns_under_screen_off_stays_dark_until_input() {
            let mut h = locks_after_a_minute(0, 90);
            let power = replugged_under(&mut h, crate::idle::screen_off);
            assert_eq!(power, [Some(false), Some(true)]);
        }

        #[test]
        fn a_monitor_that_returns_to_a_dark_console_in_lock_mode_stays_dark_until_input() {
            let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
            let power = replugged_under(&mut h, crate::idle::console_off);
            assert_eq!(power, [Some(false), Some(true)]);
        }
    }

    mod fade {
        use std::time::Duration;

        use crate::config::Config;
        use crate::harness::Harness;
        use crate::power::{Call, Hint, Report, capture_calls, report};

        /// On battery, 5 s into the 10 s fade before the lock at 60 s; `on_mains` is the
        /// `lock_after` of mains power.
        fn fading(on_mains: u32) -> Harness {
            let mut config = Config::default();
            config.idle.lock_after = on_mains;
            config.idle_battery.lock_after = Some(60);
            config.idle.lock_fade = 10;
            config.idle.blank_after = 0;
            config.idle.screen_off_after = 0;
            config.idle.suspend_after = 0;
            let mut h = Harness::with_config(config);
            h.output("eDP-1", 800, 600);
            report(&mut h.state, Report::OnBattery(true));
            crate::idle::setup(&mut h.state);
            crate::idle::idle_for(&mut h.state, Duration::from_secs(55));
            assert!(!h.state.idle.dim.is_empty(), "the desktop fades");
            h
        }

        fn assert_lifted(h: &Harness) {
            assert!(h.state.idle.dim.is_empty(), "the grey goes");
            assert!(!h.state.idle.steps.dimming);
        }

        #[test]
        fn an_inhibitor_during_the_fade_lifts_the_grey_and_the_idle_hint() {
            let mut h = fading(600);
            let calls = capture_calls(&mut h.state);
            while calls.try_recv().is_ok() {}
            h.state.idle.bus_inhibited = true;
            crate::idle::inhibition_changed(&mut h.state);
            assert_lifted(&h);
            assert_eq!(calls.try_recv(), Ok(Call::Hint(Hint::Idle(false))));
        }

        #[test]
        fn a_prompt_opened_under_the_grey_waits_for_the_picture_once_the_grey_lifts() {
            const KEY_ESC: u32 = 1;
            let mut h = fading(600);
            let out = h.state.scene.outputs()[0].clone();
            h.state.test_power.push((out.clone(), true));
            crate::consent::tests::open_location_prompt(&mut h);
            crate::consent::tests::arm(&mut h);
            h.state.idle.bus_inhibited = true;
            crate::idle::inhibition_changed(&mut h.state);
            assert_lifted(&h);
            assert!(crate::wake::awaits_picture(&h.state));
            h.key(KEY_ESC, true);
            h.key(KEY_ESC, false);
            assert_eq!(h.state.dialogs.views.len(), 1, "no key answers it yet");
            crate::wake::rendered(&mut h.state, &out, true, false);
            crate::wake::presented(&mut h.state, &out);
            h.dispatch();
            assert!(!crate::wake::awaits_picture(&h.state));
            h.key(KEY_ESC, true);
            h.key(KEY_ESC, false);
            assert_eq!(h.state.dialogs.views.len(), 1, "its arm delay starts again");
        }

        #[test]
        fn mains_power_that_locks_later_or_never_lifts_the_grey() {
            for on_mains in [600, 0] {
                let mut h = fading(on_mains);
                report(&mut h.state, Report::OnBattery(false));
                assert_lifted(&h);
            }
        }

        #[test]
        fn mains_power_with_the_fade_already_due_keeps_the_grey() {
            let mut h = fading(62);
            report(&mut h.state, Report::OnBattery(false));
            assert!(!h.state.idle.dim.is_empty());
        }
    }
}
