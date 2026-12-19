//! How long each balloon stays up, and the timer that takes it down. A clock stands still while
//! the pointer is on the stack. A balloon with buttons whose sender leaves its time to the server
//! also counts down only while the user gives input after it came up: each key or pointer event
//! keeps its clock running for `INPUT_RUNS`, so a user away from the computer finds it still there.

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use std::time::{Duration, Instant};

use crate::compositor::State;

use super::motion::leave;
use super::reply::collapse_idle;
use super::stack::{display_next, step_aside, untimed};
use super::{
    Balloon, CRITICAL_YIELD_MS, NotifyView, REASON_EXPIRED, REPLY_IDLE, hovered, index_of,
};

/// How long one input keeps the clocks of balloons with buttons running.
pub(super) const INPUT_RUNS: Duration = Duration::from_secs(5);

/// A balloon's time on screen: running toward `due`, or paused with `left` to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Clock {
    due: Option<Instant>,
    left: Option<Duration>,
}

impl Clock {
    /// `None` never runs out.
    pub(super) fn start(ms: Option<i32>, now: Instant) -> Clock {
        Clock {
            due: ms
                .filter(|&ms| ms > 0)
                .map(|ms| now + Duration::from_millis(ms as u64)),
            left: None,
        }
    }

    pub(super) fn pause(&mut self, now: Instant) {
        if let Some(due) = self.due.take() {
            self.left = Some(due.saturating_duration_since(now));
        }
    }

    pub(super) fn resume(&mut self, now: Instant) {
        if let Some(left) = self.left.take() {
            self.due = Some(now + left);
        }
    }

    pub(super) fn due(&self) -> Option<Instant> {
        self.due
    }

    /// The time to go at `now`; `None` never runs out.
    pub(super) fn left(&self, now: Instant) -> Option<Duration> {
        self.due
            .map(|due| due.saturating_duration_since(now))
            .or(self.left)
    }
}

/// Balloon `i`'s clock runs `ms` from now, unless [`held`].
pub(super) fn restart(v: &mut NotifyView, i: usize, ms: Option<i32>) {
    let now = Instant::now();
    let Some(b) = v.stack.get(i) else {
        return;
    };
    let mut clock = Clock::start(ms, now);
    if held(v, b, now) {
        clock.pause(now);
    }
    v.stack[i].clock = clock;
}

/// Whether `b`'s clock stands still at `now`: the pointer is on the stack, or `b` waits for
/// input and none came since it showed in the last [`INPUT_RUNS`].
pub(super) fn held(v: &NotifyView, b: &Balloon, now: Instant) -> bool {
    let active = v
        .last_input
        .is_some_and(|t| t >= b.shown_at && now < t + INPUT_RUNS);
    hovered(v) || (waits_for_input(b) && !active)
}

/// A balloon offering buttons on the server's own time, with no reply open (whose own idle time
/// runs); a sender that names a time keeps it.
fn waits_for_input(b: &Balloon) -> bool {
    b.reply.is_none()
        && !untimed(&b.item)
        && (b.item.note())
            .is_some_and(|n| n.expire_timeout < 0 && n.button_actions().next().is_some())
}

/// The user gave input: the clocks of balloons with buttons run until [`INPUT_RUNS`] passes
/// without any.
pub fn input(state: &mut State) {
    if !state.notify.stack.iter().any(waits_for_input) {
        return;
    }
    state.notify.last_input = Some(Instant::now());
    if hold_clocks(state) {
        rearm(state);
    }
    if state.notify.input_timer.is_none() {
        arm_input_timer(state);
    }
}

/// Stops the clocks of balloons with buttons once [`INPUT_RUNS`] passed since the last input.
fn arm_input_timer(state: &mut State) {
    let timer = Timer::from_duration(INPUT_RUNS);
    let token = state.handle.insert_source(timer, |_, _, state| {
        let now = Instant::now();
        let ends = state.notify.last_input.map(|t| t + INPUT_RUNS);
        if let Some(left) = ends.filter(|&e| e > now).map(|e| e - now) {
            return TimeoutAction::ToDuration(left);
        }
        state.notify.input_timer = None;
        if hold_clocks(state) {
            rearm(state);
        }
        TimeoutAction::Drop
    });
    match token {
        Ok(t) => state.notify.input_timer = Some(t),
        Err(e) => log::warn!("notification input timer: {}", e.error),
    }
}

pub(super) fn reply_idle_ms() -> Option<i32> {
    Some(REPLY_IDLE.as_millis() as i32)
}

/// Holds each clock that is [`held`] and lets the others run, so each keeps the time it had
/// left; true on a change.
pub(super) fn hold_clocks(state: &mut State) -> bool {
    let now = Instant::now();
    let v = &mut state.notify;
    let mut moved = false;
    for i in 0..v.stack.len() {
        let hold = held(v, &v.stack[i], now);
        let b = &mut v.stack[i];
        let was = b.clock;
        if hold {
            b.clock.pause(now);
        } else {
            b.clock.resume(now);
        }
        moved |= b.clock != was;
    }
    moved
}

/// Arms `timer` for the earliest clock in the stack.
pub(super) fn rearm(state: &mut State) {
    if let Some(t) = state.notify.timer.take() {
        state.handle.remove(t);
    }
    let Some(next) = state
        .notify
        .stack
        .iter()
        .filter_map(|b| b.clock.due())
        .min()
    else {
        return;
    };
    let wait = next.saturating_duration_since(Instant::now());
    match state
        .handle
        .insert_source(Timer::from_duration(wait), |_, _, state| {
            state.notify.timer = None;
            due(state);
            TimeoutAction::Drop
        }) {
        Ok(t) => state.notify.timer = Some(t),
        Err(e) => log::warn!("notification timer: {}", e.error),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Due {
    Expire,
    /// The reply row has sat untouched for `REPLY_IDLE`.
    Collapse,
    /// The reply row is open with the pointer in the balloon: another `REPLY_IDLE`.
    Wait,
}

pub(super) fn due_step(replying: bool, pointer_in: bool) -> Due {
    match (replying, pointer_in) {
        (false, _) => Due::Expire,
        (true, false) => Due::Collapse,
        (true, true) => Due::Wait,
    }
}

pub(super) fn due(state: &mut State) {
    let now = Instant::now();
    let ripe: Vec<u64> = state
        .notify
        .stack
        .iter()
        .filter(|b| b.clock.due().is_some_and(|d| d <= now))
        .map(|b| b.serial)
        .collect();
    for serial in ripe {
        let Some(i) = index_of(&state.notify, serial) else {
            continue;
        };
        let b = &state.notify.stack[i];
        match due_step(b.reply.is_some(), b.pointer_in) {
            Due::Expire => expired(state, i),
            Due::Collapse => collapse_idle(state),
            Due::Wait => restart(&mut state.notify, i, reply_idle_ms()),
        }
    }
    rearm(state);
}

/// A transient notification closes with its balloon; any other stays open in the history. A
/// critical one that stays until dealt with only checks whether it steps aside for the queue.
fn expired(state: &mut State, i: usize) {
    if i >= state.notify.stack.len() {
        return;
    }
    if untimed(&state.notify.stack[i].item) {
        restart(&mut state.notify, i, Some(CRITICAL_YIELD_MS));
        if step_aside(state) {
            display_next(state);
        }
        return;
    }
    let b = state.notify.stack.remove(i);
    let gone = b.item.note().filter(|n| n.transient).map(|n| n.id);
    leave(state, b);
    if let Some(id) = gone {
        crate::tray::notification_closed(state, id, REASON_EXPIRED);
    }
    display_next(state);
}
