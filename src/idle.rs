//! ext-idle-notify-v1, idle-inhibit-v1, wlr-output-power-management-v1 and the compositor's own
//! idle timer: with no input it starts the screen saver (`saverview`), dims and locks, powers the
//! outputs off and runs the standby command, each after its own time of `Config::idle_for`.
//!
//! What a program, a recording or a window rule holds off ([`inhibited`]) pauses all of it, but
//! only while the session is unlocked. Any other fullscreen window holds off the saver alone. A
//! remote-control session holds off screen-off and suspend, even while locked; a remote client
//! elsewhere (`power::remote_elsewhere`) or a session off the seat holds off suspend.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use smithay::{
    backend::input::{InputBackend, InputEvent, Keycode},
    output::Output,
    reexports::{
        calloop::RegistrationToken,
        wayland_server::{DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    },
    wayland::{
        compositor::{HookId, add_destruction_hook, remove_destruction_hook},
        idle_inhibit::{IdleInhibitHandler, IdleInhibitManagerState},
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
    },
};

use reprisescene::RectId;

use crate::compositor::State;
use crate::config::IdleConfig;
use crate::outputpower::OutputPowerState;

/// When the dim before the lock starts, in ms of idle time; 0 when there is no dim (no lock, or
/// `lock_fade` 0). A fade longer than `lock_after` starts at once and is cut short by the lock.
/// Never 0 while a dim is wanted: `pending` reads 0 as disabled.
pub fn dim_after_ms(cfg: &IdleConfig) -> u64 {
    if cfg.lock_after == 0 || cfg.lock_fade == 0 {
        return 0;
    }
    (cfg.lock_after as u64 * 1000).saturating_sub(cfg.lock_fade as u64 * 1000).max(1)
}

/// Which of `outputs`, each `(on, or None: unknown; the timer switched it off)`, the timer turns on
/// or off. Of those off it wakes only its own, or all when a client switched off every one.
pub fn power_targets(outputs: &[(Option<bool>, bool)], on: bool) -> Vec<usize> {
    let by_client = outputs.iter().all(|o| *o == (Some(false), false));
    let acts = |&(lit, recorded): &(Option<bool>, bool)| match on {
        true => (recorded || by_client) && lit != Some(true),
        false => lit == Some(true),
    };
    (0..outputs.len()).filter(|&i| acts(&outputs[i])).collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Steps {
    pub locked_fired: bool,
    /// Outputs are powered off by the idle timer (not by a client through output-power-management).
    pub screen_off: bool,
    pub blanked: bool,
    pub suspended: bool,
    pub dimming: bool,
}

impl Steps {
    /// Milliseconds from now until the next idle deadline, or `None` when nothing is pending: every
    /// timeout disabled, every pending step already fired, or `inhibited`. `elapsed_ms` is the time
    /// since the last input; `saver_ms` the saver's own count, `None` while it is held.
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
            if after_ms == 0 || done { None } else { Some(after_ms.saturating_sub(elapsed_ms)) }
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

/// How often activity reaches the idle-notify clients: each time walks every client's seat, which a
/// 1000 Hz mouse would do 1000 times a second. The last activity of a burst still reaches them, at
/// most this late.
const NOTIFY_EVERY: Duration = Duration::from_millis(50);

/// How long past the last input a screen recording holds the idle steps off, so one left running
/// cannot keep the desktop unlocked for good.
const RECORDING_HOLD: Duration = Duration::from_secs(2 * 60 * 60);

pub struct IdleState {
    pub notifier: IdleNotifierState<State>,
    notified_at: Option<Instant>,
    notify_timer: Option<RegistrationToken>,
    pub output_power: OutputPowerState,
    timer: Option<RegistrationToken>,
    /// Live idle-inhibit-v1 inhibitors by surface: how many, and the hook that drops the entry
    /// with its surface.
    inhibitors: HashMap<WlSurface, (usize, HookId)>,
    /// An inhibitor came or went this loop turn; `turn_end` applies it once.
    inhibitors_changed: bool,
    /// Some peer holds an `org.freedesktop.ScreenSaver` cookie. No surface stands behind it, so it
    /// counts whatever is on screen. Set by the tray's ScreenSaver service (`tray::screensaver`).
    pub bus_inhibited: bool,
    since_activity: Instant,
    /// The last input itself, which the end of a hold leaves alone.
    last_input: Instant,
    /// The later of the last input and the end of the last fullscreen hold: the saver counts from
    /// here, so it does not start the moment a video leaves fullscreen.
    saver_since: Instant,
    /// No screen shows a window to anybody ([`unseen_settles`]).
    pub(crate) unseen: bool,
    /// What `inhibition_changed` last saw of `saver_held`.
    was_saver_held: bool,
    /// What `inhibition_changed` last told the notifier, so only a real
    /// change restarts the countdown.
    was_inhibited: bool,
    pub steps: Steps,
    /// A hold refused the standby step, which is due again without it ([`sleep_free`]).
    pub(crate) sleep_waits: bool,
    /// `arm` ran since the last change to the steps: activity alone then leaves the timer as it is
    /// (it fires, finds nothing due and arms the remainder) instead of a new timer per input event.
    deadline_current: bool,
    dim: Vec<RectId>,
    dim_since: Instant,
    powered_off: Vec<Output>,
    /// Set while the last key event is a press that lifted the dark.
    pub(crate) lit_by: Option<Keycode>,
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
        IdleInhibitManagerState::new::<State>(dh);
        IdleState {
            notifier: IdleNotifierState::new_with_filter(
                dh,
                handle,
                crate::sandbox::filter("ext_idle_notifier_v1"),
            ),
            notified_at: None,
            notify_timer: None,
            output_power: OutputPowerState::new(dh),
            timer: None,
            inhibitors: HashMap::new(),
            inhibitors_changed: false,
            bus_inhibited: false,
            since_activity: Instant::now(),
            last_input: Instant::now(),
            saver_since: Instant::now(),
            unseen: false,
            was_saver_held: false,
            was_inhibited: false,
            steps: Steps::default(),
            sleep_waits: false,
            deadline_current: false,
            dim: Vec::new(),
            dim_since: Instant::now(),
            powered_off: Vec::new(),
            lit_by: None,
            console: ConsoleIdle::default(),
        }
    }
}

/// Whether `event` is the user's doing: everything but devices coming and going and switches (a lid
/// that closes is no activity; one that opens wakes the outputs itself).
pub fn is_activity<B: InputBackend>(event: &InputEvent<B>) -> bool {
    !matches!(
        event,
        InputEvent::DeviceAdded { .. }
            | InputEvent::DeviceRemoved { .. }
            | InputEvent::SwitchToggle { .. }
            | InputEvent::Special(_)
    )
}

#[cfg(test)]
thread_local! {
    static SHOWS_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Whether an inhibitor on `s` counts: `s` is part of a window, layer surface or popup that shows.
fn shows(state: &State, s: &WlSurface) -> bool {
    #[cfg(test)]
    SHOWS_CALLS.set(SHOWS_CALLS.get() + 1);
    if !s.is_alive() {
        return false;
    }
    let root = crate::constraint::root_of(s);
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

/// Whether anything holds the idle timer off. Nothing does under the lock, which covers every
/// surface: nobody could see what keeps the screen on.
fn inhibited(state: &State) -> bool {
    if state.desktop_locked() {
        return false;
    }
    state.idle.bus_inhibited
        || recording_hold(state).is_some()
        || fullscreen_shown(state).any(|w| w.keep_awake)
        || state.idle.inhibitors.keys().any(|s| shows(state, s))
}

fn fullscreen_shown(state: &State) -> impl Iterator<Item = &crate::window::Window> {
    (state.windows.iter())
        .filter(|w| w.fullscreen && w.mapped && !w.hidden() && state.on_current_desktop(w.id))
}

/// Whether a fullscreen window shows, which holds the saver off. A video
/// player without an idle inhibitor counts; the desktop's lock covers it.
fn saver_held(state: &State) -> bool {
    !state.desktop_locked() && fullscreen_shown(state).next().is_some()
}

/// The saver's elapsed ms, `None` while a fullscreen window holds it off.
fn saver_ms(state: &State) -> Option<u64> {
    (!saver_held(state)).then(|| state.idle.saver_since.elapsed().as_millis() as u64)
}

/// Once what holds the idle clock or covers a window may have changed. The countdown starts from
/// zero as the last inhibitor goes: time spent inhibited does not count.
pub fn inhibition_changed(state: &mut State) {
    state.widgets_cover_changed();
    state.mark_all_suspended();
    crate::capture::locks_changed(state);
    let held = saver_held(state);
    if held != state.idle.was_saver_held {
        log::info!("idle: saver {}", if held { "held by a fullscreen window" } else { "released" });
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
    log::info!("idle: {}", if inhibited { "inhibited" } else { "no longer inhibited" });
    state.idle.was_inhibited = inhibited;
    state.idle.notifier.set_is_inhibited(inhibited);
    if !inhibited {
        state.idle.since_activity = Instant::now();
        state.idle.saver_since = Instant::now();
    }
    arm(state);
}

/// Whether an output is lit; one with no power state, as a remote client's, counts.
pub fn screen_lit(state: &State) -> bool {
    let mut outputs = state.scene.outputs().iter();
    outputs.any(|o| crate::backend::output_power(state, o) != Some(false))
}

/// Suspends the windows as the last screen goes dark or the session leaves the seat, and wakes
/// them once somebody can see them. Run from `State::turn_end`.
pub fn unseen_settles(state: &mut State) {
    let unseen = !state.view().viewed || !screen_lit(state) && !state.remote_controlled();
    if std::mem::replace(&mut state.idle.unseen, unseen) != unseen {
        state.mark_all_suspended();
        if unseen {
            // No frame waits for it here.
            reprisefs::malloc::trim();
        }
    }
}

/// Applies the inhibitors that came or went this turn, once: a client's batch of requests costs
/// one scan instead of one per request. Run from `State::turn_end`.
pub fn inhibitors_settle(state: &mut State) {
    if std::mem::take(&mut state.idle.inhibitors_changed) {
        inhibition_changed(state);
    }
}

/// Whether every one of `outputs` is off. One of unknown power (a virtual output) counts as on:
/// somebody may be working there.
fn all_off<'a>(state: &State, outputs: impl IntoIterator<Item = &'a Output>) -> bool {
    let mut outputs = outputs.into_iter().peekable();
    outputs.peek().is_some()
        && outputs.all(|o| crate::backend::output_power(state, o) == Some(false))
}

/// Whether the next input lights the desktop's outputs: after the screen-off step, or once a
/// client switched off the last that was lit.
fn screens_off(state: &State) -> bool {
    state.idle.steps.screen_off || all_off(state, crate::console::desk_outputs(state))
}

/// [`screens_off`] for the Console outputs in lock mode.
fn console_screens_off(state: &State) -> bool {
    state.idle.console.off || all_off(state, &console_outputs(state))
}

/// Whether the saver, the dim or dark outputs hide the desktop.
fn dark(state: &State) -> bool {
    let covered = !state.idle.dim.is_empty() || crate::saverview::running(state);
    state.idle.steps.blanked || covered || screens_off(state)
}

/// Called from every input path before the input is handled: lifts the blank and the dim, powers
/// the outputs back on, runs the clocks of balloons with buttons, restarts the countdown, and tells
/// `wake` whether it lifted the dark. In lock mode the computer's own input restarts only the
/// Console side's clock, and the rest wakes only the Remote outputs.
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

/// [`notify_activity`] for the key `code`, before it is handled. A release with the screens off is
/// no activity: its press may have turned them off, or run a command that did.
pub fn key_activity(state: &mut State, code: Keycode, pressed: bool) {
    let console = crate::console::physical(state);
    let off = if console { console_screens_off(state) } else { screens_off(state) };
    if off && !pressed {
        return;
    }
    let lifts = off || !console && dark(state);
    state.idle.lit_by = (pressed && lifts).then_some(code);
    notify_activity(state);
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
    if screens_off(state) {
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
    if console_screens_off(state) {
        state.idle.console.off = false;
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
    let after = state.config.idle_for(state.power.on_battery).screen_off_after;
    let Some(since) = state.idle.console.since else {
        return;
    };
    if after == 0 || state.idle.console.off {
        return;
    }
    let left = Duration::from_secs(after.into()).saturating_sub(since.elapsed());
    state.idle.console.timer =
        Some(crate::timers::once(&state.handle, left.max(Duration::from_millis(1)), |state| {
            state.idle.console.timer = None;
            log::info!("idle: the computer's own outputs off");
            console_off(state);
        }));
}

/// After a sleep, time off the seat or a pulled cable the countdown starts again. That is no
/// activity: the outputs, the lock and idle-notify clients stay as they are until input.
pub fn resumed(state: &mut State) {
    let now = Instant::now();
    state.idle.since_activity = now;
    state.idle.saver_since = now;
    state.idle.steps.resumed();
    arm(state);
}

/// Nothing holds off sleep any more. The timer runs a refused standby step again only while it is
/// still due, so not once input or the charger came.
pub fn sleep_free(state: &mut State) {
    if std::mem::take(&mut state.idle.sleep_waits) {
        state.idle.steps.suspended = false;
        arm(state);
    }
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

/// Activity `since` the clients last heard (None: never), with a timer `armed` or not: at once when
/// they last heard `NOTIFY_EVERY` ago or more, else from a timer when that much has passed.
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
    state.idle.notify_timer = Some(crate::timers::once(&state.handle, left, |state| {
        state.idle.notify_timer = None;
        state.idle.notified_at = None;
        notify_clients(state);
    }));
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
    let next =
        state.idle.steps.next_deadline_ms(&config(state), elapsed, saver_ms(state), held).or_else(
            || {
                let left = recording_hold(state).filter(|_| held)?;
                Some(left.as_millis() as u64)
            },
        );
    if let Some(t) = state.idle.timer.take() {
        state.handle.remove(t);
    }
    if let Some(ms) = next {
        state.idle.timer =
            Some(crate::timers::once(&state.handle, Duration::from_millis(ms.max(1)), |state| {
                state.idle.timer = None;
                fired(state);
            }));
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
        crate::power::act(
            state,
            crate::config::PowerAction::Standby,
            crate::lockview::Origin::Console,
            crate::sessionend::SleepBy::Idle,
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

/// The grey the desktop dims to before the lock. Scene rects take premultiplied colour, so a partly
/// faded rect is `DIM_GREY * t` at alpha `t`.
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

/// Re-cover the outputs after a layout change while dimming: the rects are rebuilt at the fade's
/// current shade, so the clock keeps running. No-op when nothing is dimming.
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
        let r = state.scene.rect_create(state.layers.lock, (b.width, b.height), color);
        state.scene.set_position(r, b.x, b.y);
        rects.push(r);
    }
    rects
}

fn dim_progress(state: &State, now: Instant) -> f32 {
    let fade_ms = config(state).lock_fade as f32 * 1000.0;
    let elapsed = now.saturating_duration_since(state.idle.dim_since).as_millis() as f32;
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

/// The screen saver step: `[screensaver] name` over every output, above the lock screen, so a
/// locked session shows it too (Photos as Blank), until the next input (`saverview`).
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
        log::warn!("could not set {} power {}", output.name(), if on { "on" } else { "off" });
        return;
    }
    if on {
        crate::wake::output_on(state, output);
        crate::netspeed::sync(state);
        crate::nightlight::output_on(state, output);
        if state.dialogs.views.last().is_some_and(|v| &v.output == output) {
            state.redraw_top_dialog();
        }
    }
    state.widgets_cover_changed();
}

/// Switch the desktop's outputs (`console::on_desk`) off, or back on ([`power_targets`]), for the
/// idle timer.
pub fn set_outputs_powered(state: &mut State, on: bool) {
    let outputs: Vec<Output> = (state.scene.outputs().iter())
        .filter(|o| crate::console::on_desk(state, o))
        .cloned()
        .collect();
    power_outputs(state, outputs, on);
}

fn power_outputs(state: &mut State, outputs: Vec<Output>, on: bool) {
    let pairs: Vec<(Option<bool>, bool)> = outputs
        .iter()
        .map(|o| (crate::backend::output_power(state, o), state.idle.powered_off.contains(o)))
        .collect();
    let targets: Vec<Output> =
        power_targets(&pairs, on).into_iter().map(|i| outputs[i].clone()).collect();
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

impl State {
    /// A client of the output power protocol switches `output`.
    pub(crate) fn set_output_power(&mut self, output: &Output, on: bool) {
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
            crate::wake::wait_for(self, vec![output.clone()]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;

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
        let ms = Duration::from_millis;
        for (what, since, armed, want) in [
            ("the first activity", None, false, Notify::Now),
            ("too soon", Some(ms(20)), false, Notify::After(ms(30))),
            ("the interval is over", Some(ms(80)), false, Notify::Now),
            ("a timer is armed", Some(ms(20)), true, Notify::Armed),
            ("an armed timer is due", Some(ms(80)), true, Notify::Armed),
        ] {
            assert_eq!(notify_step(since, armed), want, "{what}");
        }
    }

    fn cfg(lock: u32, off: u32) -> IdleConfig {
        IdleConfig { lock_after: lock, screen_off_after: off, ..IdleConfig::default() }
    }

    #[test]
    fn suspend_step_is_pending_like_the_others() {
        let c = IdleConfig { suspend_after: 30, ..cfg(0, 0) };
        assert_eq!(Steps::default().next_deadline_ms(&c, 1000, Some(1000), false), Some(29_000));
        assert_eq!(
            Steps { suspended: true, ..Steps::default() }.next_deadline_ms(
                &c,
                1000,
                Some(1000),
                false
            ),
            None
        );
        let mut woke = Steps { suspended: true, locked_fired: true, ..Steps::default() };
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
        let c = IdleConfig { lock_fade: 5, ..cfg(60, 0) };
        assert_eq!(dim_after_ms(&c), 55_000);
        assert_eq!(Steps::default().next_deadline_ms(&c, 1000, Some(1000), false), Some(54_000));
        assert_eq!(
            Steps { dimming: true, ..Steps::default() }.next_deadline_ms(
                &c,
                56_000,
                Some(56_000),
                false
            ),
            Some(4_000)
        );
        assert_eq!(dim_after_ms(&IdleConfig { lock_fade: 5, ..cfg(0, 0) }), 0);
        assert_eq!(dim_after_ms(&IdleConfig { lock_fade: 90, ..cfg(60, 0) }), 1);
    }

    #[test]
    fn the_earliest_pending_deadline_wins() {
        let none = Steps::default();
        let locked = Steps { locked_fired: true, ..Steps::default() };
        let off = Steps { screen_off: true, ..Steps::default() };
        let both = Steps { locked_fired: true, screen_off: true, ..Steps::default() };
        let blank = IdleConfig { blank_after: 60, ..cfg(600, 900) };
        for (what, steps, c, elapsed, saver, inhibited, want) in [
            ("the lock", none, cfg(600, 900), 0, Some(0), false, Some(600_000)),
            (
                "the rest of the lock",
                none,
                cfg(600, 900),
                100_000,
                Some(100_000),
                false,
                Some(500_000),
            ),
            ("the screen first", none, cfg(600, 30), 0, Some(0), false, Some(30_000)),
            ("locked", locked, cfg(600, 900), 600_000, Some(600_000), false, Some(300_000)),
            ("locked and off", both, cfg(600, 900), 900_000, Some(900_000), false, None),
            ("the lock is overdue", none, cfg(600, 900), 700_000, Some(700_000), false, Some(0)),
            ("both are overdue", none, cfg(600, 900), 1_000_000, Some(1_000_000), false, Some(0)),
            ("off before the lock", off, cfg(600, 30), 30_000, Some(30_000), false, Some(570_000)),
            ("a held saver", none, blank.clone(), 100_000, None, false, Some(500_000)),
            ("the saver", none, blank.clone(), 100_000, Some(100_000), false, Some(0)),
            ("a saver held until now", none, blank, 300_000, Some(10_000), false, Some(50_000)),
            ("no lock", none, cfg(0, 900), 0, Some(0), false, Some(900_000)),
            ("no screen off", none, cfg(600, 0), 0, Some(0), false, Some(600_000)),
            ("neither", none, cfg(0, 0), 0, Some(0), false, None),
            ("inhibited", none, cfg(600, 900), 0, Some(0), true, None),
        ] {
            assert_eq!(steps.next_deadline_ms(&c, elapsed, saver, inhibited), want, "{what}");
        }
    }

    #[test]
    fn waking_only_touches_what_the_timer_switched_off_or_all_that_clients_did() {
        let (on, off) = (Some(true), Some(false));
        let live = [(on, false), (off, false), (on, false), (None, false)];
        assert_eq!(power_targets(&live, false), vec![0, 2]);
        let asleep = [(off, true), (off, false), (off, true)];
        assert_eq!(power_targets(&asleep, true), vec![0, 2]);
        let partly_awake = [(on, true), (off, false), (off, true)];
        assert_eq!(power_targets(&partly_awake, true), vec![2]);
        assert_eq!(power_targets(&[(off, false), (off, false)], true), vec![0, 1]);
        for lit in [on, None] {
            assert!(power_targets(&[(off, false), (lit, false)], true).is_empty(), "{lit:?}");
        }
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
    fn an_inhibitor_counts_only_on_a_surface_that_shows() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        let bare = h.bare_surface_drawn(&mut c, 10, 10);
        assert!(!shows(&h.state, &bare), "a surface with no role shows nowhere");
        let flyout = h.map_flyout(&mut c);
        let flyout = h.server_object(&c, &flyout);
        assert!(shows(&h.state, &flyout), "a mapped layer surface shows");
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let menu = h.map_popup(&mut c, t, 100, 80);
        let menu = h.server_object(&c, &menu.surface);
        assert!(shows(&h.state, &menu), "a popup on a shown window shows");
    }

    #[test]
    fn a_full_screen_windows_hold_rests_while_its_tab_is_hidden_or_it_is_minimized() {
        for by_rule in [false, true] {
            let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
            h.state.config.window_rules = vec![crate::windowrules::WindowRule {
                app_id: "a".into(),
                keep_awake: Some(by_rule),
                ..Default::default()
            }];
            let [t, u] = ["a", "b"].map(|id| h.map_toplevel(&mut c, id, 300, 200));
            h.state.join_tabs(u.id, t.id, 1, false);
            h.state.select_tab(t.id);
            h.state.set_fullscreen(t.id, true);
            h.roundtrip(&mut c);
            if !by_rule {
                let surface = h.state.win(t.id).unwrap().wl_surface().clone();
                h.state.inhibit(surface);
                inhibition_changed(&mut h.state);
            }
            let stands = |h: &crate::harness::Harness| {
                let full = h.state.win(t.id).is_some_and(|w| w.fullscreen);
                (full, h.state.idle.was_inhibited)
            };
            assert_eq!(stands(&h), (true, true), "{by_rule}");
            h.state.select_tab(u.id);
            h.roundtrip(&mut c);
            assert_eq!(stands(&h), (false, false), "hidden, {by_rule}");
            h.state.select_tab(t.id);
            h.roundtrip(&mut c);
            assert_eq!(stands(&h), (true, true), "shown again, {by_rule}");
            h.state.set_minimized(t.id, true);
            h.roundtrip(&mut c);
            assert_eq!(stands(&h), (true, false), "minimized, {by_rule}");
            h.state.set_minimized(t.id, false);
            h.state.set_fullscreen(t.id, false);
            h.roundtrip(&mut c);
            assert_eq!(stands(&h), (false, !by_rule), "a frame again, {by_rule}");
        }
    }

    #[test]
    fn ten_thousand_inhibitors_scan_once_per_turn() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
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
        assert!(!h.state.idle.was_inhibited, "inhibitors on a surface with no role hold nothing");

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
        assert!(h.state.idle.inhibitors.is_empty(), "the last one removes the entry");

        let flyout = h.map_flyout(&mut c);
        let held = manager.create_inhibitor(&flyout, &c.qh(), ());
        h.roundtrip(&mut c);
        assert!(
            h.state.idle.was_inhibited,
            "an inhibitor on a mapped layer surface holds the idle timer off"
        );
        held.destroy();
        h.roundtrip(&mut c);
        assert!(!h.state.idle.was_inhibited, "the idle timer runs again once its inhibitor goes");
    }

    #[test]
    fn a_destroyed_surface_drops_its_live_inhibitors() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        let bare = h.bare_client_surface(&mut c);
        let manager: ZwpIdleInhibitManagerV1 = c.bind("zwp_idle_inhibit_manager_v1", 1);
        let _held: Vec<_> = (0..3).map(|_| manager.create_inhibitor(&bare, &c.qh(), ())).collect();
        h.roundtrip(&mut c);
        assert_eq!(h.state.idle.inhibitors.len(), 1);
        bare.destroy();
        h.roundtrip(&mut c);
        assert!(h.state.idle.inhibitors.is_empty());
        assert!(!h.state.idle.inhibitors_changed, "the turn applied it");
        assert!(!h.state.idle.was_inhibited);
    }

    #[test]
    fn a_step_due_in_the_turn_an_inhibitor_comes_waits_for_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.idle.screen_off_after = 60;
        let mut c = h.connect();
        let flyout = h.map_flyout(&mut c);
        let flyout = h.server_object(&c, &flyout);
        IdleInhibitHandler::inhibit(&mut h.state, flyout);
        idle_for(&mut h.state, Duration::from_secs(61));
        assert!(!h.state.idle.steps.screen_off, "the inhibitor holds the outputs on");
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
            assert!(c.side.idle.is_empty(), "150 ms after the input, still active");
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
        use crate::compositor::State;
        use crate::config::Config;
        use crate::eis::Kind;
        use crate::harness::Harness;
        use crate::power::{Report, report};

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
        fn only_a_battery_in_use_sleeps_the_computer_by_default() {
            // None: a computer without a battery.
            for (on_battery, off_by_6, asleep_by_21) in
                [(None, false, false), (Some(false), false, false), (Some(true), true, true)]
            {
                let mut config = Config::default();
                config.idle.lock_after = 0;
                config.power.standby = String::new();
                let mut h = Harness::with_config(config);
                h.output("eDP-1", 800, 600);
                if let Some(v) = on_battery {
                    report(&mut h.state, Report::OnBattery(v));
                }
                crate::idle::notify_activity(&mut h.state);
                idle(&mut h, 6 * 60_000);
                let steps = |h: &Harness| h.state.idle.steps;
                assert_eq!(steps(&h).screen_off, off_by_6, "{on_battery:?}");
                assert!(!steps(&h).suspended, "{on_battery:?}");
                idle(&mut h, 15 * 60_000);
                assert_eq!(steps(&h).suspended, asleep_by_21, "{on_battery:?}");
                assert!(steps(&h).screen_off, "{on_battery:?}");
            }
        }

        #[test]
        fn a_remote_sender_holds_screen_off_and_suspend() {
            let mut h = laptop(0);
            let peer = h.ei_remote_session();
            crate::idle::notify_activity(&mut h.state);
            idle(&mut h, 5000);
            assert!(!h.state.idle.steps.screen_off);
            assert!(!h.state.idle.steps.suspended);

            crate::lockview::lock(&mut h.state);
            crate::idle::notify_activity(&mut h.state);
            idle(&mut h, 5000);
            assert!(!h.state.idle.steps.screen_off, "locked, the outputs stay powered");
            assert!(!h.state.idle.steps.suspended, "locked, no standby");

            h.ei_close(peer);
            h.run_for(100);
            assert!(h.state.idle.steps.screen_off, "the outputs go off once the sender is gone");
            assert!(h.state.idle.steps.suspended, "standby once the sender is gone");
        }

        #[test]
        fn a_return_to_the_seat_and_a_pulled_cable_restart_the_idle_countdown() {
            type Does = fn(&mut State);
            let rows: [(&str, Does, Does); 2] = [
                ("the seat", crate::backend::pause_session, |s| {
                    crate::backend::activate_session(s);
                    crate::idle::config_changed(s);
                }),
                (
                    "the cable",
                    |s| {
                        let idle = &mut s.config.idle;
                        idle.battery.suspend_after = Some(std::mem::take(&mut idle.suspend_after));
                    },
                    |s| report(s, Report::OnBattery(true)),
                ),
            ];
            for (row, away, back) in rows {
                let mut h = laptop(0);
                crate::idle::notify_activity(&mut h.state);
                away(&mut h.state);
                idle(&mut h, 3500);
                let dark = h.state.idle.steps.screen_off;
                assert!(!h.state.idle.steps.suspended, "{row}: no standby before");
                back(&mut h.state);
                h.run_for(100);
                assert!(!h.state.idle.steps.suspended, "{row}: no standby right after");
                assert_eq!(h.state.idle.steps.screen_off, dark, "{row}: the screens stay");
                idle(&mut h, 3000);
                assert!(h.state.idle.steps.suspended, "{row}: standby 3 s after");
            }
        }

        #[test]
        fn a_remote_client_elsewhere_holds_off_suspend_like_remote_control() {
            let mut h = laptop(0);
            crate::power::remote_elsewhere_changed(&mut h.state, true);
            crate::idle::notify_activity(&mut h.state);
            idle(&mut h, 3500);
            assert!(h.state.idle.steps.screen_off, "this console's outputs go off");
            assert!(!h.state.idle.steps.suspended);

            crate::power::remote_elsewhere_changed(&mut h.state, false);
            h.run_for(100);
            assert!(h.state.idle.steps.suspended, "standby once the client is gone");
        }

        #[test]
        fn a_remote_session_starting_wakes_the_outputs() {
            let mut h = laptop(0);
            crate::idle::notify_activity(&mut h.state);
            idle(&mut h, 2500);
            assert!(h.state.idle.steps.screen_off, "the outputs go off at 2 s");
            assert!(!h.state.idle.steps.suspended, "no standby before 3 s");

            let _peer = h.ei_remote_session();
            assert!(!h.state.idle.steps.screen_off);
            idle(&mut h, 5000);
            assert!(!h.state.idle.steps.screen_off);
            assert!(!h.state.idle.steps.suspended);
        }

        #[test]
        fn a_sender_other_than_the_remote_desktop_server_holds_nothing() {
            let mut h = laptop(0);
            let _peer = h.ei_keyboard(Kind::Sender);
            crate::idle::notify_activity(&mut h.state);
            idle(&mut h, 5000);
            assert!(h.state.idle.steps.screen_off);
            assert!(h.state.idle.steps.suspended);
        }

        #[test]
        fn a_remote_sender_does_not_hold_the_lock() {
            let mut h = laptop(2);
            let _peer = h.ei_remote_session();
            crate::idle::notify_activity(&mut h.state);
            idle(&mut h, 3000);
            assert!(h.state.console_locked());
        }
    }

    mod unlock {
        use std::time::Duration;

        use smithay::{backend::input::InputTime, wayland::idle_inhibit::IdleInhibitHandler as _};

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
            crate::idle::notify_activity(&mut h.state);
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
            assert!(h.state.console_locked());
            crate::lockview::unlock(&mut h.state);
            assert!(!h.state.console_locked());
            idle(&mut h, 30);
            assert!(!h.state.console_locked(), "the clock restarts at the unlock");
            idle(&mut h, 31);
            assert!(h.state.console_locked(), "locked again 61 s after the unlock");
        }

        fn record(h: &mut Harness) {
            let output = h.state.scene.outputs()[0].clone();
            h.state.recording =
                Some(crate::screenrecord::Recording::running(crate::screenrecord::Target {
                    output,
                    part: crate::screenrecord::Part::Screen,
                }));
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
        fn a_full_screen_window_closed_with_its_picture_up_lifts_what_it_held() {
            let mut h = locks_after_a_minute(30, 0);
            let (mut c, t) = h.client("test.app", 300, 200);
            h.state.set_fullscreen(t.id, true);
            h.roundtrip(&mut c);
            let surface = h.state.win(t.id).unwrap().wl_surface().clone();
            h.state.inhibit(surface);
            // The turn weighs the new inhibitor, so the close below finds none waiting.
            h.roundtrip(&mut c);
            let holds = |h: &Harness| (h.state.idle.was_saver_held, h.state.idle.was_inhibited);
            assert_eq!(holds(&h), (true, true));
            c.destroy_role(t);
            h.roundtrip(&mut c);
            assert!(h.state.win(t.id).is_none());
            assert_eq!(holds(&h), (false, false));
            assert!(h.state.idle.timer.is_some());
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
            assert!(crate::saverview::running(&h.state));
            assert_eq!(crate::backend::output_power(&h.state, &out), Some(false));
            crate::lockview::unlock(&mut h.state);
            assert!(!crate::saverview::running(&h.state));
            assert!(!h.state.idle.steps.screen_off);
            assert_eq!(crate::backend::output_power(&h.state, &out), Some(true));
            assert!(!h.state.idle.steps.is_idle());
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
        fn the_key_that_had_a_client_switch_the_screens_off_lights_them_with_its_next_press() {
            const ENTER: u32 = 28 + 8;
            let desktop = || {
                let mut h = Harness::new();
                h.output("eDP-1", 800, 600);
                (h, None)
            };
            let lock_mode = || {
                let (h, portal, lock) = crate::console::tests::in_lock_mode();
                (h, Some((portal, lock)))
            };
            for (mut h, _held) in [desktop(), lock_mode()] {
                let out = h.state.scene.outputs()[0].clone();
                h.state.test_power.push((out.clone(), true));
                key(&mut h, ENTER, true);
                h.state.set_output_power(&out, false);
                for (pressed, lit) in [(false, false), (true, true), (false, true)] {
                    key(&mut h, ENTER, pressed);
                    let on = crate::backend::output_power(&h.state, &out);
                    assert_eq!(on, Some(lit), "pressed: {pressed}");
                }
            }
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

        #[cfg(target_env = "gnu")]
        #[test]
        fn free_heap_goes_back_as_the_last_screen_goes_dark() {
            // The memory is the whole process's.
            if !reprisebus::testsession::alone(|_| ()) {
                return;
            }
            let mut h = locks_after_a_minute(0, 90);
            let out = h.state.scene.outputs()[0].clone();
            h.state.test_power.push((out, true));
            h.run_for(50);
            // 16 MB of blocks, and as much free between them.
            let blocks: Vec<_> = vec![vec![1u8; 32 << 10]; 1024].into_iter().step_by(2).collect();
            let private = || {
                let all = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap();
                let line = all.lines().find(|l| l.starts_with("Anonymous:")).unwrap();
                line.split_whitespace().nth(1).unwrap().parse::<usize>().unwrap() << 10
            };
            let used = private();
            crate::idle::screen_off(&mut h.state);
            h.run_for(50);
            let left = private();
            assert!(left + (8 << 20) < used, "{used} bytes, {left} with the screen off");
            drop(blocks);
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
        use crate::harness::keys::*;
        use std::time::Duration;

        use crate::config::Config;
        use crate::harness::Harness;
        use crate::power::{Call, Hint, Report, capture_calls, report};

        /// On battery, 5 s into the 10 s fade before the lock at 60 s; `on_mains` is the
        /// `lock_after` of mains power.
        fn fading(on_mains: u32) -> Harness {
            let mut config = Config::default();
            config.idle.lock_after = on_mains;
            config.idle.battery.lock_after = Some(60);
            config.idle.lock_fade = 10;
            config.idle.blank_after = 0;
            config.idle.screen_off_after = 0;
            config.idle.suspend_after = 0;
            let mut h = Harness::with_config(config);
            h.output("eDP-1", 800, 600);
            report(&mut h.state, Report::OnBattery(true));
            crate::idle::notify_activity(&mut h.state);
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
            let mut h = fading(600);
            let out = h.state.scene.outputs()[0].clone();
            h.state.test_power.push((out.clone(), true));
            crate::consent::tests::open_location_prompt(&mut h);
            crate::consent::tests::arm(&mut h);
            h.state.idle.bus_inhibited = true;
            crate::idle::inhibition_changed(&mut h.state);
            assert_lifted(&h);
            assert!(crate::wake::awaits_picture(&h.state));
            h.tap_key(KEY_ESC);
            assert_eq!(h.state.dialogs.views.len(), 1, "no key answers it yet");
            crate::wake::rendered(&mut h.state, &out, true, false);
            crate::wake::presented(&mut h.state, &out);
            h.dispatch();
            assert!(!crate::wake::awaits_picture(&h.state));
            h.tap_key(KEY_ESC);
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
