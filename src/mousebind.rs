//! Binds that end in a mouse trigger ("Super+Ctrl+WheelDown", "Super+Back"), matched before a
//! client or the shell sees the event. A matched button's press and its release reach no one; so
//! does each notch of a bound wheel direction, partial ones included, and the bind runs once per
//! whole notch. Only a wheel fires: a touchpad's finger scroll or a continuous source never does.

use smithay::backend::input::{AxisSource, ButtonState};
use smithay::input::pointer::AxisFrame;

use crate::compositor::State;
use crate::config::{Action, Keybind, Trigger};
use crate::input::Interaction;
use crate::keyroute::Modes;
use crate::keys;
use repriseconf::keybind::Mouse;

/// `held`: buttons whose press ran a bind, so their releases are used up too.
#[derive(Debug, Default)]
pub struct MouseBinds {
    pub(crate) held: Vec<u32>,
    wheel: [Carry; 2],
}

/// Kept only while the same device turns the same way with the same modifiers held, and no longer
/// than [`CARRY_IDLE_MS`] between turns.
#[derive(Debug, Default)]
struct Carry {
    from: Option<(Option<String>, u32, Mouse)>,
    at_ms: u32,
    turn: reprisekit::pointer::WheelCarry,
}

const CARRY_IDLE_MS: u32 = 1000;

/// None where the login or lock screen, a gesture, a capture or a popup owns the input; under a
/// shortcuts inhibitor or a dialog with the keyboard only what passes a dialog.
pub fn mouse_route(modes: &Modes, mods: u32, m: Mouse, binds: &[Keybind]) -> Vec<Action> {
    if modes.greeter
        || modes.locked
        || modes.captured
        || modes.saver_preview
        || modes.dragging
        || modes.keyboard_interaction
        || modes.bar_drag
        || modes.pointer_move
        || modes.region_open
        || modes.switcher_open
        || modes.calendar_open
        || crate::keyroute::owns_presses(modes)
    {
        return Vec::new();
    }
    let actions: Vec<Action> = (binds.iter())
        .filter(|b| b.mods == mods && b.trigger == Trigger::Mouse(m))
        .map(|b| b.action.clone())
        .collect();
    if modes.shortcuts_inhibited || modes.dialog_has_keyboard {
        return actions
            .into_iter()
            .filter(crate::keyroute::passes_dialog)
            .collect();
    }
    crate::keyroute::desktop_close(actions, modes)
}

/// `axis` is 0 for horizontal, 1 for vertical.
fn wheel_trigger(axis: usize, v: i32) -> Mouse {
    match (axis, v > 0) {
        (0, true) => Mouse::WheelRight,
        (0, false) => Mouse::WheelLeft,
        (_, true) => Mouse::WheelDown,
        (_, false) => Mouse::WheelUp,
    }
}

impl State {
    /// Caps and Num Lock left out.
    pub(crate) fn held_mods(&self) -> u32 {
        (self.seat.get_keyboard()).map_or(0, |k| keys::mask(&k.modifier_state()))
            & (keys::MOD_SHIFT | keys::MOD_CTRL | keys::MOD_ALT | keys::MOD_LOGO)
    }

    /// Empty while a pointer gesture, a client's grab or a drag holds the pointer.
    fn mouse_actions(&self, m: Mouse) -> (u32, Vec<Action>) {
        let mods = self.held_mods();
        let gesture = self.interaction != Interaction::Idle
            || self.drag_running()
            || self.seat.get_pointer().is_some_and(|p| p.is_grabbed());
        if mods == 0 || gesture || crate::console::physical(self) {
            return (mods, Vec::new());
        }
        let actions = mouse_route(&self.key_modes(), mods, m, &self.config.keybinds);
        (mods, actions)
    }

    /// The press or notch counts as input to Reprise (`Turns`), as a key bind does.
    fn run_mouse_binds(&mut self, mods: u32, actions: &[Action]) {
        self.input_to_reprise();
        for a in actions {
            self.run_action(a, mods);
        }
    }

    /// Before anything else hears the button. True when the event was used up.
    pub(crate) fn mouse_bind_button(&mut self, button: u32, state: ButtonState) -> bool {
        let held = &mut self.mouse_binds.held;
        if state == ButtonState::Released {
            let at = held.iter().position(|&b| b == button);
            return at.map(|i| held.remove(i)).is_some();
        }
        // A second press: the first one's release was lost (lock mode took it).
        held.retain(|&b| b != button);
        let Some(m) = Mouse::button(button).filter(|m| m.bindable()) else {
            return false;
        };
        let (mods, actions) = self.mouse_actions(m);
        if actions.is_empty() {
            return false;
        }
        self.mouse_binds.held.push(button);
        // As a key bind's press does.
        self.keys_saw_button();
        self.run_mouse_binds(mods, &actions);
        true
    }

    /// `v120` is (horizontal, vertical), 120 a notch, before `[mouse] scroll_speed`; `device` is
    /// None for a remote or emulated one. Returns what is left of the frame for the shell or a
    /// client, None when the binds took all of it.
    pub fn wheel_binds(
        &mut self,
        device: Option<String>,
        mut frame: AxisFrame,
        v120: [f64; 2],
    ) -> Option<AxisFrame> {
        let turn = v120.map(|v| v.round() as i32);
        let source = frame.source.unwrap_or(AxisSource::Continuous);
        if !matches!(source, AxisSource::Wheel | AxisSource::WheelTilt) || turn == [0, 0] {
            return Some(frame);
        }
        let now = frame.time.millis();
        let mut taken = [false; 2];
        let mut fire = Vec::new();
        for (axis, v) in turn.into_iter().enumerate() {
            if v == 0 {
                continue;
            }
            let trigger = wheel_trigger(axis, v);
            let (mods, actions) = self.mouse_actions(trigger);
            let carry = &mut self.mouse_binds.wheel[axis];
            if actions.is_empty() {
                *carry = Carry::default();
                continue;
            }
            let from = Some((device.clone(), mods, trigger));
            if carry.from != from || now.wrapping_sub(carry.at_ms) > CARRY_IDLE_MS {
                *carry = Carry {
                    from,
                    ..Carry::default()
                };
            }
            carry.at_ms = now;
            taken[axis] = true;
            let notches = carry.turn.notches(v, 0.0).unsigned_abs();
            if notches > 0 {
                fire.push((mods, actions, notches));
            }
        }
        if taken == [false; 2] {
            return Some(frame);
        }
        // Only a whole notch uses up the StickyKeys latch, or the latched modifiers would be gone
        // before the notch completes.
        self.keys_saw_pointer();
        self.key_input.ctrl_tap.spoil();
        if !fire.is_empty() {
            self.aids_button();
        }
        for (mods, actions, notches) in fire {
            for _ in 0..notches {
                self.run_mouse_binds(mods, &actions);
            }
        }
        let mut v120 = frame.v120.unwrap_or_default();
        if taken[0] {
            (frame.axis.0, v120.0) = (0.0, 0);
        }
        if taken[1] {
            (frame.axis.1, v120.1) = (0.0, 0);
        }
        frame.v120 = frame.v120.map(|_| v120);
        (frame.axis != (0.0, 0.0)).then_some(frame)
    }
}

#[cfg(test)]
mod tests;
