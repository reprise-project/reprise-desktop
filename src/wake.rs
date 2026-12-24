//! A wake: the input or power change that lifts the dark, the presses it swallows, and the
//! prompts' wait for the picture after it.
//!
//! The dark is Reprise's own idle darkness: the saver (a Preview too), the dim before the lock
//! and screen-off. An output a client switched off is no part of it, since input leaves it off.
//! Neither rule below applies while the lock or the login screen is up ([`guarded`]).
//! - The input that lifts the dark only wakes the screen when it presses something: a key, a
//!   button, a wheel step, a finger, a tablet tip, a stylus or pad button, a pad ring, strip or
//!   dial step. That press, every press from the same source while it is held, and their
//!   releases reach no client, no shell surface and no shortcut. Motion, gestures and a
//!   touchpad's scroll are delivered.
//! - A lift, a client powering an output on (after an off [`CLIENT_OFF_FLOOR`] says counts)
//!   and a return to the seat each start an episode: prompts ([`State::prompt_window`] and the
//!   compositor's consent forms) take no input until every output on has presented a frame,
//!   or [`PICTURE_CAP`] after the episode started, then start their arm delay again
//!   ([`State::rearm_consent`]). Outputs joining an episode never move its deadline; one
//!   switched off or removed leaves it.
//! - A prompt shown on an output a client keeps switched off takes no input unless its middle
//!   lies on an output that is on and presented a frame since it came on ([`unseen`]). One that
//!   maps or takes the keyboard there, or whose output a client switches off, moves to an output
//!   that is on, when there is one ([`show_prompt`], [`show_prompts`]); so does one a placer pass
//!   leaves there. Reprise's own screen-off is no part of it.

use std::time::{Duration, Instant};

use smithay::backend::input::AxisSource;
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use reprisekit::controls::form::CONSENT_ARM;
use reprisescene::NodeId;

use crate::compositor::State;
use crate::inputproto::InputSource;
use crate::sessionlock::CoverWait;
use crate::window::WindowId;

/// How long after an episode starts prompts arm without a picture.
pub const PICTURE_CAP: Duration = Duration::from_secs(5);

/// How long a client keeps an output off before its power-on starts an episode, so a client
/// toggling the power cannot keep restarting the prompts' arm delay. A shorter off still starts
/// one when the keyboard moved or prompts re-armed while the output was off, when a prompt
/// changed on the output ([`prompt_changed`]) since its last frame presented, or when a prompt
/// took the keyboard there, or an episode re-armed it there ([`Shown::rearmed`]), less than
/// [`CONSENT_ARM`] before the off.
pub const CLIENT_OFF_FLOOR: Duration = Duration::from_secs(1);

/// A press a wake swallowed, held until its release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// An xkb keycode.
    Key(u32),
    Button(u32),
    /// The tablet tool's tip (`BTN_TOUCH`) or a stylus button.
    Tool(u32),
    /// A pad's button, by its number.
    Pad(u32),
    PadKey(u32),
}

#[derive(Default)]
pub struct Wake {
    /// An input is being handled (`State::with_source`). A lift outside one (a lid opening, a
    /// remote session starting) swallows nothing.
    handling: bool,
    /// The input being handled lifted the dark: its press only wakes.
    lifting: bool,
    /// The presses swallowed and not yet released, by source.
    pub(crate) held: Vec<(InputSource, Press)>,
    picture: Option<Picture>,
    client_off: Vec<ClientOff>,
    /// Counts each keyboard focus change and each re-arm of the prompts.
    moves: u64,
    shown: Vec<Shown>,
    /// The window the keyboard entered last; None after a surface of no window or nothing.
    entered: Option<WindowId>,
    /// Outputs that presented a frame since they were added or last came on.
    presenting: Vec<Output>,
    /// A re-arm moves the keyboard: its leave and enter change no prompt.
    rearming: bool,
}

/// An output a client switched off.
struct ClientOff {
    output: Output,
    at: Instant,
    moves: u64,
    /// [`Shown::changes`] then, when the output had presented every one.
    shown: Option<u64>,
}

/// How many times a prompt changed on `output` ([`prompt_changed`]), as of now, of the frame it
/// queued last and of the frame it presented last.
#[derive(Clone)]
struct Shown {
    output: Output,
    changes: u64,
    queued: u64,
    presented: u64,
    /// The count just after a prompt last took the keyboard there ([`Change::Keyboard`]).
    keyboard: u64,
    /// When the first frame showing that presented.
    keyboard_shown: Option<Instant>,
    /// When an episode's end re-armed a prompt shown here, its picture already up.
    rearmed: Option<Instant>,
}

/// What changed on a prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// It drew something new.
    Drew,
    /// It took the keyboard, which starts its arm delay.
    Keyboard,
}

/// One episode's wait for the picture.
struct Picture {
    wait: CoverWait<Output>,
    #[cfg(test)]
    deadline: Instant,
    timer: Option<RegistrationToken>,
    /// A frame ended the wait; the prompts re-arm once the frame's work is done.
    ending: bool,
}

/// Whether the lock or the login screen is up, whose own paths take the input that wakes it.
pub fn guarded(state: &State) -> bool {
    state.desktop_locked() || state.host == crate::compositor::Host::Greeter
}

/// An input starts (`State::with_source`); whether it is the outermost.
pub fn input_starts(state: &mut State) -> bool {
    let outer = !std::mem::replace(&mut state.wake.handling, true);
    if outer {
        state.wake.lifting = false;
    }
    outer
}

/// The input `input_starts` began ends; a lift it brought swallows nothing after it.
pub fn input_ends(state: &mut State, outer: bool) {
    if outer {
        state.wake.handling = false;
        state.wake.lifting = false;
    }
}

/// Activity (`idle::notify_activity`); `lifted` when it lifted the dark. An input's lift
/// swallows its press; any lift starts an episode.
pub fn activity(state: &mut State, lifted: bool) {
    let guarded = guarded(state);
    state.wake.lifting = lifted && state.wake.handling && !guarded;
    if lifted && !guarded {
        let on: Vec<Output> = state.scene.outputs().to_vec();
        wait_for(state, on);
    }
}

/// Whether `press` going down (or up) from the source being handled stays away from everything:
/// the press of an input that lifted the dark, any press from its source while one it swallowed
/// is held, and the release of each.
pub fn swallows(state: &mut State, press: Press, down: bool) -> bool {
    let key = (state.inputproto.source, press);
    let w = &mut state.wake;
    let held = w.held.iter().position(|p| *p == key);
    // A press of one still held means its release was lost.
    let was = held.map(|i| w.held.remove(i)).is_some();
    if !down {
        return was;
    }
    if !swallows_step(state) {
        return false;
    }
    state.wake.held.push(key);
    true
}

/// [`swallows`] for an input with no release: a wheel or pad step, or a finger, whose up finds
/// no route.
pub fn swallows_step(state: &mut State) -> bool {
    let source = state.inputproto.source;
    let w = &mut state.wake;
    std::mem::take(&mut w.lifting) || w.held.iter().any(|(s, _)| *s == source)
}

/// [`swallows_step`] for a scroll from `source`: a wheel's, not a touchpad's.
pub fn swallows_wheel(state: &mut State, source: Option<AxisSource>) -> bool {
    matches!(source, Some(AxisSource::Wheel | AxisSource::WheelTilt)) && swallows_step(state)
}

/// `source`'s devices went away, or (None) the session paused: the releases of the presses it
/// swallowed will not come.
pub fn forget_held(state: &mut State, source: Option<InputSource>) {
    (state.wake.held).retain(|(s, _)| source.is_some_and(|source| *s != source));
}

/// Prompts also wait for a frame on each of `outputs` that is on: an episode starts, or the
/// running one waits for them too. Whoever lit them has asked for that frame.
pub fn wait_for(state: &mut State, outputs: Vec<Output>) {
    if guarded(state) {
        return;
    }
    let on: Vec<Output> = outputs.into_iter().filter(|o| presents(state, o)).collect();
    if let Some(p) = state.wake.picture.as_mut() {
        on.into_iter().for_each(|o| p.wait.add(o));
        return;
    }
    let deadline = Instant::now() + picture_cap();
    let timer = state
        .handle
        .insert_source(Timer::from_deadline(deadline), |_, _, state| {
            if let Some(p) = state.wake.picture.as_mut() {
                p.timer = None;
                log::warn!("wake: no picture in time; prompts arm without it");
                end(state);
            }
            TimeoutAction::Drop
        });
    let timer = match timer {
        Ok(t) => t,
        Err(e) => {
            // Without a deadline the wait could hold the prompts for good.
            log::error!("wake timer: {}; prompts arm without the picture", e.error);
            if !state.desktop_locked() {
                state.rearm_consent();
            }
            return;
        }
    };
    state.wake.picture = Some(Picture {
        wait: CoverWait::new(on),
        #[cfg(test)]
        deadline,
        timer: Some(timer),
        ending: false,
    });
    settle(state, false);
}

#[cfg(test)]
thread_local! {
    static TEST_CAP: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

/// [`PICTURE_CAP`], or in a test the cap [`set_test_cap`] set.
fn picture_cap() -> Duration {
    #[cfg(test)]
    if let Some(cap) = TEST_CAP.get() {
        return cap;
    }
    PICTURE_CAP
}

/// Episodes this test thread starts end `cap` after they start, without a picture.
#[cfg(test)]
pub fn set_test_cap(cap: Duration) {
    TEST_CAP.set(Some(cap));
}

/// A client is about to switch `output` off.
pub fn client_off(state: &mut State, output: &Output) {
    let shown = shown(&state.wake, output);
    let w = &mut state.wake;
    w.client_off.retain(|c| c.output != *output);
    w.client_off.push(ClientOff {
        output: output.clone(),
        at: Instant::now(),
        moves: w.moves,
        shown: shown.seen().then_some(shown.changes),
    });
}

/// A client switched `output` back on: an episode starts unless the output was off for less than
/// [`CLIENT_OFF_FLOOR`], neither the keyboard nor the prompts moved meanwhile, and no prompt
/// changed on it since the last frame it presented before the off.
pub fn client_on(state: &mut State, output: &Output) {
    let changes = shown(&state.wake, output).changes;
    let w = &mut state.wake;
    let off = (w.client_off.iter().position(|c| c.output == *output))
        .map(|i| w.client_off.swap_remove(i));
    let blip = off.is_some_and(|c| {
        c.at.elapsed() < CLIENT_OFF_FLOOR && c.moves == w.moves && c.shown == Some(changes)
    });
    if !blip {
        wait_for(state, vec![output.clone()]);
    }
}

fn shown(w: &Wake, output: &Output) -> Shown {
    let fresh = || Shown {
        output: output.clone(),
        changes: 0,
        queued: 0,
        presented: 0,
        keyboard: 0,
        keyboard_shown: None,
        rearmed: None,
    };
    (w.shown.iter().find(|s| s.output == *output)).map_or_else(fresh, Shown::clone)
}

fn shown_mut<'a>(w: &'a mut Wake, output: &Output) -> &'a mut Shown {
    let i = match w.shown.iter().position(|s| s.output == *output) {
        Some(i) => i,
        None => {
            w.shown.push(shown(w, output));
            w.shown.len() - 1
        }
    };
    &mut w.shown[i]
}

impl Shown {
    /// Whether the output presented every prompt change, the last keyboard change and re-arm at
    /// least [`CONSENT_ARM`] ago, so a prompt that armed there armed in sight.
    fn seen(&self) -> bool {
        let old = |t: Option<Instant>| t.is_none_or(|t| t.elapsed() >= CONSENT_ARM);
        self.presented == self.changes && old(self.keyboard_shown) && old(self.rearmed)
    }
}

/// A prompt changed on `outputs`, or on every output when none shows it (hidden, or not placed
/// yet): a client switching one off before it presented that may hide a prompt that arms unseen.
pub fn prompt_changed(state: &mut State, outputs: Vec<Output>, change: Change) {
    let outputs = match outputs.is_empty() {
        true => state.scene.outputs().to_vec(),
        false => outputs,
    };
    for o in &outputs {
        let s = shown_mut(&mut state.wake, o);
        s.changes += 1;
        if change == Change::Keyboard {
            s.keyboard = s.changes;
        }
    }
}

/// [`prompt_changed`] for prompt window `w`, on the outputs showing it.
pub fn prompt_window_changed(state: &mut State, w: WindowId, change: Change) {
    let outputs = window_outputs(state, w);
    prompt_changed(state, outputs, change);
}

/// The scene node of window `w`'s surface.
fn window_node(state: &State, w: WindowId) -> Option<NodeId> {
    let node = (state.win(w)).and_then(|x| state.scene.surface_node(x.wl_surface()));
    node.map(Into::into)
}

/// The outputs showing window `w`.
pub(crate) fn window_outputs(state: &State, w: WindowId) -> Vec<Output> {
    window_node(state, w).map_or_else(Vec::new, |n| state.scene.outputs_of(n))
}

/// Whether prompt `node` shows on an output a client keeps off with its middle on no output that is
/// on and presented since it came on; one of unknown power (a virtual output) never counts.
pub fn unseen(state: &State, node: Option<NodeId>) -> bool {
    let Some(node) = node else {
        return false;
    };
    let outputs = state.scene.outputs_of(node);
    let held_off = |o: &Output| {
        crate::backend::output_power(state, o) == Some(false)
            && state.wake.client_off.iter().any(|c| c.output == *o)
    };
    if !outputs.iter().any(held_off) {
        return false;
    }
    let Some(e) = state.scene.extents(node) else {
        return false;
    };
    let middle = (e.loc.x + e.size.w / 2, e.loc.y + e.size.h / 2);
    !outputs.iter().any(|o| {
        presents(state, o)
            && state.wake.presenting.contains(o)
            && reprisescene::output_rect(o).is_some_and(|r| r.contains(middle))
    })
}

/// [`unseen`] for window `w`.
pub fn window_unseen(state: &State, w: WindowId) -> bool {
    unseen(state, window_node(state, w))
}

/// A desk output that is on for a prompt to move to: one that presented a frame since it came on
/// before one that didn't, and the pointer's before the rest.
pub fn lit_output(state: &State) -> Option<Output> {
    let p = state.pointer_location();
    let pointed = state.output_at(p.x, p.y);
    let lit = (state.carry_outputs().into_iter())
        .filter(|o| crate::backend::output_power(state, o) == Some(true));
    // Reversed, so a tie goes to the first.
    let rank = |o: &Output| {
        (
            state.wake.presenting.contains(o),
            Some(o) == pointed.as_ref(),
        )
    };
    lit.rev().max_by_key(rank)
}

/// A client switched an output off, or a placer pass ran: each prompt window and consent form
/// [`unseen`] where it is moves to a lit output ([`show_prompt`]).
pub fn show_prompts(state: &mut State) {
    let prompts: Vec<WindowId> = (state.windows.iter().map(|x| x.id))
        .filter(|&w| state.prompt_window(w))
        .collect();
    for w in prompts {
        show_prompt(state, w);
    }
    state.show_consent_forms();
}

/// Prompt window `w` mapped, took the keyboard or lost its output: [`unseen`] there, it moves to a
/// lit output, and a short off there waits until it was in sight for its arm.
pub fn show_prompt(state: &mut State, w: WindowId) {
    if !state.prompt_window(w) || !window_unseen(state, w) {
        return;
    }
    let Some(o) = lit_output(state) else {
        return;
    };
    let Some(before) = state.win(w).map(|x| x.frame_rect()) else {
        return;
    };
    if state.fit_output(w).as_ref() == Some(&o) {
        // Mostly on `o` already, its middle elsewhere: `move_to_output` keeps it, so centre it.
        let (area, r) = (state.usable_area(Some(&o)), before);
        state.move_to(
            w,
            area.x + (area.width - r.width) / 2,
            area.y + (area.height - r.height) / 2,
        );
    } else {
        state.move_to_output(w, &o);
    }
    if state.win(w).map(|x| x.frame_rect()) == Some(before) {
        return;
    }
    // Placed anew, as a user move places it: the placer won't take it back home.
    if let Some(win) = state.win_mut(w) {
        win.way = None;
    }
    prompt_window_changed(state, w, Change::Keyboard);
}

/// The keyboard entered window `w`, or (None) a surface of no window or nothing: a prompt window
/// it was not in last counts as changed, unless a re-arm moved it ([`rearming`]).
pub fn entered(state: &mut State, w: Option<WindowId>) {
    let last = std::mem::replace(&mut state.wake.entered, w);
    let rearming = state.wake.rearming;
    let changed = w.filter(|&w| last != Some(w) && !rearming && state.prompt_window(w));
    if let Some(w) = changed {
        prompt_window_changed(state, w, Change::Keyboard);
        // Smithay calls this with the keyboard locked; the move waits for the loop.
        state.insert_idle_woken(move |state| show_prompt(state, w));
    }
}

/// Whether a re-arm is moving the keyboard ([`rearming`]).
pub fn is_rearming(state: &State) -> bool {
    state.wake.rearming
}

/// Runs `f`, a re-arm's keyboard leave and enter, as no prompt change.
pub fn rearming(state: &mut State, f: impl FnOnce(&mut State)) {
    let was = std::mem::replace(&mut state.wake.rearming, true);
    f(state);
    state.wake.rearming = was;
}

/// [`prompt_changed`]'s count on `output` now, which a frame composed now shows.
pub fn changes(state: &State, output: &Output) -> u64 {
    shown(&state.wake, output).changes
}

/// A frame composed when the count on `output` was `changes` ([`changes`]) is on its way to the
/// screen.
pub fn queued(state: &mut State, output: &Output, changes: u64) {
    shown_mut(&mut state.wake, output).queued = changes;
}

/// The keyboard moved, or the prompts re-armed: a prompt may have armed while no picture showed.
pub fn keyboard_moved(state: &mut State) {
    state.wake.moves = state.wake.moves.wrapping_add(1);
}

/// Backdates each client power-off by `by`.
#[cfg(test)]
pub fn age_client_off(state: &mut State, by: Duration) {
    (state.wake.client_off.iter_mut()).for_each(|c| c.at -= by);
}

/// Backdates when each output showed a prompt taking the keyboard or re-arming by `by`.
#[cfg(test)]
pub fn age_shown(state: &mut State, by: Duration) {
    for s in &mut state.wake.shown {
        s.keyboard_shown = s.keyboard_shown.map(|t| t - by);
        s.rearmed = s.rearmed.map(|t| t - by);
    }
}

fn presents(state: &State, output: &Output) -> bool {
    crate::backend::output_power(state, output) == Some(true)
}

/// Whether prompts still wait for the picture.
pub fn awaits_picture(state: &State) -> bool {
    state.wake.picture.is_some()
}

/// The running episode's deadline.
#[cfg(test)]
pub fn deadline(state: &State) -> Option<Instant> {
    state.wake.picture.as_ref().map(|p| p.deadline)
}

/// Ends the episode once every output has shown a frame; `later` from a frame's own path, so the
/// keyboard leave and enter wait for the next turn of the loop.
fn settle(state: &mut State, later: bool) {
    let Some(p) = state.wake.picture.as_mut() else {
        return;
    };
    if !p.wait.done() || p.ending {
        return;
    }
    if !later {
        return end(state);
    }
    p.ending = true;
    state.handle.insert_idle(|state| {
        // An output may have joined the wait since.
        match state.wake.picture.as_mut() {
            Some(p) if p.ending && p.wait.done() => end(state),
            Some(p) => p.ending = false,
            None => {}
        }
    });
}

/// The episode ends, by its picture or its deadline: prompts start their arm delay again.
pub(crate) fn end(state: &mut State) {
    let Some(p) = state.wake.picture.take() else {
        return;
    };
    if let Some(t) = p.timer {
        state.handle.remove(t);
    }
    if state.desktop_locked() {
        return;
    }
    state.rearm_consent();
    if let Some(outputs) = state.keyboard_prompt_outputs() {
        let outputs = match outputs.is_empty() {
            true => state.scene.outputs().to_vec(),
            false => outputs,
        };
        let now = Instant::now();
        (outputs.iter()).for_each(|o| shown_mut(&mut state.wake, o).rearmed = Some(now));
    }
}

/// `output` finished a frame: `drawn` queued one to present, `empty` had nothing new to show.
pub fn rendered(state: &mut State, output: &Output, drawn: bool, empty: bool) {
    let Some(p) = state.wake.picture.as_mut() else {
        return;
    };
    if drawn {
        p.wait.queued(output);
    } else if empty {
        p.wait.forget(output);
    }
    settle(state, true);
}

pub fn presented(state: &mut State, output: &Output) {
    // A flip that completes after a client switched the output off is no frame since it came on.
    if presents(state, output) && !state.wake.presenting.contains(output) {
        state.wake.presenting.push(output.clone());
    }
    let s = shown_mut(&mut state.wake, output);
    if s.presented < s.keyboard && s.keyboard <= s.queued {
        s.keyboard_shown = Some(Instant::now());
    }
    s.presented = s.queued;
    let Some(p) = state.wake.picture.as_mut() else {
        return;
    };
    p.wait.presented(output);
    settle(state, true);
}

/// `output` went dark or away: there is no picture to wait for on it.
pub fn output_off(state: &mut State, output: &Output) {
    state.wake.presenting.retain(|o| o != output);
    let Some(p) = state.wake.picture.as_mut() else {
        return;
    };
    p.wait.forget(output);
    settle(state, false);
}

pub fn outputs_changed(state: &mut State) {
    let live: Vec<Output> = state.scene.outputs().to_vec();
    (state.wake.client_off).retain(|c| live.contains(&c.output));
    (state.wake.shown).retain(|s| live.contains(&s.output));
    (state.wake.presenting).retain(|o| live.contains(o));
    let Some(p) = state.wake.picture.as_mut() else {
        return;
    };
    p.wait.retain(|o| live.contains(o));
    settle(state, false);
}

#[cfg(test)]
mod tests {
    use smithay::backend::input::{ButtonState, InputTime};
    use smithay::output::Output;
    use smithay::utils::Point;

    use crate::compositor::{Host, State};
    use crate::consent::tests::{arm, entered_afresh, open_location_prompt};
    use crate::harness::{Harness, TestClient, Toplevel};
    use crate::inputproto::InputSource;
    use crate::mapfocus::{
        TEST_BLUETOOTH_PID, TEST_NETAGENT_PID, TEST_NETWORK_PID, TEST_PROMPT_PID,
    };
    use crate::outputpower::OutputPowerHandler;
    use reprisekit::controls::form::CONSENT_ARM;

    const KEY_ESC: u32 = 1;
    const KEY_LEFTCTRL: u32 = 29;
    const KEY_S: u32 = 31;
    const KEY_A: u32 = 30;
    const LEFT: u32 = 0x110;

    /// One input from the computer's own devices, handled as `process_input` does: activity first.
    fn input(h: &mut Harness, f: impl FnOnce(&mut State)) {
        h.from(InputSource::Physical, |s| {
            crate::idle::notify_activity(s);
            f(s);
        });
    }

    fn press(h: &mut Harness, down: bool) {
        let state = match down {
            true => ButtonState::Pressed,
            false => ButtonState::Released,
        };
        input(h, |s| s.handle_button(LEFT, state, InputTime::now()));
    }

    fn click(h: &mut Harness) {
        press(h, true);
        press(h, false);
    }

    fn key(h: &mut Harness, code: u32, down: bool) {
        h.from(InputSource::Physical, |s| {
            crate::idle::key_activity(s, (code + 8).into(), down);
            s.handle_key((code + 8).into(), down, InputTime::now())
        });
    }

    fn tap(h: &mut Harness, code: u32) {
        key(h, code, true);
        key(h, code, false);
    }

    /// An output whose power and frames count, as a monitor's do.
    fn monitor(h: &mut Harness) -> Output {
        let o = h.output("o", 800, 600);
        h.state.test_power.push((o.clone(), true));
        o
    }

    /// A window of `app_id` from process `pid` (None: this one) with the keyboard and the pointer
    /// over it.
    fn window(h: &mut Harness, pid: Option<i32>, app_id: &str) -> (TestClient, Toplevel) {
        let mut c = match pid {
            Some(pid) => h.connect_as(pid),
            None => h.connect(),
        };
        let t = h.map_toplevel(&mut c, app_id, 300, 150);
        assert_eq!(h.state.focused, Some(t.id));
        point_at(h, &t);
        h.roundtrip(&mut c);
        (c, t)
    }

    fn point_at(h: &mut Harness, t: &Toplevel) {
        let r = h.state.win(t.id).unwrap().frame_rect();
        let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
        h.pointer_to(f64::from(x), f64::from(y));
    }

    /// `o` drew and presented a frame.
    fn present(h: &mut Harness, o: &Output) {
        let changes = crate::wake::changes(&h.state, o);
        crate::wake::queued(&mut h.state, o, changes);
        crate::wake::rendered(&mut h.state, o, true, false);
        crate::wake::presented(&mut h.state, o);
        h.dispatch();
    }

    #[test]
    fn a_click_that_wakes_the_screen_reaches_nothing_and_neither_does_its_release() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let (mut c, _) = window(&mut h, None, "org.example.Editor");
        crate::idle::screen_off(&mut h.state);
        click(&mut h);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [], "the waking click is swallowed whole");
        click(&mut h);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [(LEFT, true), (LEFT, false)]);
    }

    #[test]
    fn a_key_that_wakes_the_screen_reaches_nothing_and_neither_does_its_release() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let (mut c, _) = window(&mut h, None, "org.example.Editor");
        crate::saverview::start(&mut h.state, reprisekit::saver::Kind::Blank);
        tap(&mut h, KEY_A);
        h.roundtrip(&mut c);
        assert!(!crate::saverview::running(&h.state));
        assert_eq!(c.side.keys, [], "the waking key is swallowed whole");
        tap(&mut h, KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(KEY_A, true), (KEY_A, false)]);
    }

    #[test]
    fn a_chord_started_on_a_dark_screen_reaches_nothing() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let (mut c, _) = window(&mut h, None, "org.example.Editor");
        crate::idle::screen_off(&mut h.state);
        key(&mut h, KEY_LEFTCTRL, true);
        tap(&mut h, KEY_S);
        click(&mut h);
        key(&mut h, KEY_LEFTCTRL, false);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [], "neither Ctrl nor S is heard");
        assert_eq!(c.side.buttons, [], "nor a click while Ctrl is held");
        tap(&mut h, KEY_S);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(KEY_S, true), (KEY_S, false)]);
    }

    #[test]
    fn motion_that_wakes_the_screen_is_delivered_and_the_next_click_too() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let (mut c, t) = window(&mut h, None, "org.example.Editor");
        crate::idle::screen_off(&mut h.state);
        let motions = c.side.motions;
        let r = h.state.win(t.id).unwrap().frame_rect();
        let to = Point::from((f64::from(r.x + 20), f64::from(r.y + r.height / 2)));
        input(&mut h, |s| s.pointer_to(to, InputTime::now()));
        h.roundtrip(&mut c);
        assert!(
            c.side.motions > motions,
            "the waking motion reaches the window"
        );
        click(&mut h);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [(LEFT, true), (LEFT, false)]);
    }

    #[test]
    fn a_finger_that_wakes_the_screen_reaches_nothing() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        h.add_touchscreen();
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "org.example.Editor", 300, 150);
        c.bind_touch();
        h.roundtrip(&mut c);
        let r = h.state.win(t.id).unwrap().frame_rect();
        let (x, y) = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        crate::idle::screen_off(&mut h.state);
        h.tap(x, y);
        h.roundtrip(&mut c);
        assert_eq!(c.side.touch_down_serial, 0, "the waking tap is swallowed");
        h.tap(x, y);
        h.roundtrip(&mut c);
        assert_ne!(c.side.touch_down_serial, 0, "the next tap lands");
    }

    #[test]
    fn a_remote_viewers_click_that_wakes_the_screen_reaches_nothing() {
        use crate::remotekeys::Pointer;
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let (mut c, _) = window(&mut h, None, "org.example.Editor");
        let server = h.state.keys_create(None);
        crate::idle::screen_off(&mut h.state);
        for down in [true, false, true, false] {
            h.state.keys_pointer(server, Pointer::Button(LEFT, down));
        }
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.buttons,
            [(LEFT, true), (LEFT, false)],
            "only the second click"
        );
    }

    #[test]
    fn the_login_screen_hears_the_key_that_wakes_it() {
        let mut h = Harness::with_host(crate::config::Config::default(), Host::Greeter);
        h.output("o", 800, 600);
        crate::idle::screen_off(&mut h.state);
        tap(&mut h, KEY_A);
        let keys = (h.state.greeter.heard.iter())
            .filter(|e| matches!(e, crate::greeterview::Heard::Key(_)))
            .count();
        assert_eq!(keys, 1, "the waking key reaches the login screen");
    }

    #[test]
    fn outputs_a_client_switched_off_are_no_dark_to_swallow() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, _) = window(&mut h, None, "org.example.Editor");
        h.state.set_output_power(&o, false);
        click(&mut h);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [(LEFT, true), (LEFT, false)]);
    }

    #[test]
    fn outputs_a_client_switched_off_are_no_dark_to_rearm_for() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let enters = c.side.enters;
        h.state.set_output_power(&o, false);
        input(&mut h, |s| {
            s.pointer_to((10.0, 10.0).into(), InputTime::now())
        });
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters, "motion re-arms nothing");
        crate::wake::age_client_off(&mut h.state, crate::wake::CLIENT_OFF_FLOOR);
        h.state.set_output_power(&o, true);
        h.roundtrip(&mut c);
        assert!(
            crate::wake::awaits_picture(&h.state),
            "the picture is awaited"
        );
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.enters,
            enters + 1,
            "the prompt hears the keyboard once"
        );
    }

    #[test]
    fn a_prompt_shown_only_on_outputs_a_client_keeps_off_takes_no_input() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let other = h.add_output("p", 800, 600, Some((800, 0)));
        h.state.test_power.push((other.clone(), true));
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&other, false);
        crate::wake::age_client_off(&mut h.state, crate::wake::CLIENT_OFF_FLOOR);
        h.pointer_to(1200.0, 300.0);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let use_it = |h: &mut Harness, c: &mut TestClient| {
            tap(h, KEY_A);
            click(h);
            h.roundtrip(c);
        };
        use_it(&mut h, &mut c);
        assert_eq!((c.side.keys.len(), c.side.buttons.len()), (0, 0));
        h.state.set_output_power(&other, true);
        assert!(crate::wake::awaits_picture(&h.state));
        present(&mut h, &other);
        use_it(&mut h, &mut c);
        assert_eq!(c.side.keys, [(KEY_A, true), (KEY_A, false)]);
        assert_eq!(c.side.buttons, [(LEFT, true), (LEFT, false)]);
    }

    #[test]
    fn a_prompt_opening_on_an_output_a_client_keeps_off_moves_to_one_that_is_on() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let other = h.add_output("p", 800, 600, Some((800, 0)));
        h.state.test_power.push((other.clone(), true));
        h.state.set_output_power(&other, false);
        crate::wake::age_client_off(&mut h.state, crate::wake::CLIENT_OFF_FLOOR);
        h.pointer_to(1200.0, 300.0);
        let (mut c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        assert_eq!(h.state.fit_output(t.id), Some(o));
        tap(&mut h, KEY_A);
        click(&mut h);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(KEY_A, true), (KEY_A, false)]);
        assert_eq!(c.side.buttons, [(LEFT, true), (LEFT, false)]);
    }

    #[test]
    fn a_consent_form_opening_on_an_output_a_client_keeps_off_moves_to_one_that_is_on() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let other = h.add_output("p", 800, 600, Some((800, 0)));
        h.state.test_power.push((other.clone(), true));
        h.state.set_output_power(&other, false);
        crate::wake::age_client_off(&mut h.state, crate::wake::CLIENT_OFF_FLOOR);
        h.pointer_to(1200.0, 300.0);
        open_location_prompt(&mut h);
        assert_eq!(h.state.dialogs.views[0].output, o);
        arm(&mut h);
        tap(&mut h, KEY_ESC);
        assert!(h.state.dialogs.views.is_empty(), "Escape closes it");
    }

    fn output_rect(o: &Output) -> smithay::utils::Rectangle<i32, smithay::utils::Logical> {
        reprisescene::output_rect(o).unwrap()
    }

    /// Outputs `o` and `p` side by side, both on, and the pointer on `p`.
    fn two_monitors(h: &mut Harness) -> (Output, Output) {
        let o = monitor(h);
        let p = h.add_output("p", 800, 600, Some((800, 0)));
        h.state.test_power.push((p.clone(), true));
        let r = output_rect(&p);
        h.pointer_to(f64::from(r.loc.x + 400), 300.0);
        (o, p)
    }

    /// Moves window `t` across the edge of side-by-side outputs `mostly` and `sliver` so 20 pixels
    /// of its frame lie on `sliver` and the rest on `mostly`.
    fn straddle(h: &mut Harness, t: &Toplevel, mostly: &Output, sliver: &Output) {
        let r = h.state.win(t.id).unwrap().frame_rect();
        let m = output_rect(mostly);
        let x = match m.loc.x < output_rect(sliver).loc.x {
            true => m.loc.x + m.size.w - r.width + 20,
            false => m.loc.x - 20,
        };
        h.state.move_to(t.id, x, r.y);
    }

    #[test]
    fn a_prompt_with_a_sliver_on_an_output_that_is_on_and_the_rest_on_one_kept_off_takes_no_input()
    {
        let mut h = Harness::new();
        let (o, p) = two_monitors(&mut h);
        present(&mut h, &o);
        present(&mut h, &p);
        let (mut c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        h.state.set_output_power(&p, false);
        straddle(&mut h, &t, &p, &o);
        tap(&mut h, KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [], "its middle lies on the output kept off");
        straddle(&mut h, &t, &o, &p);
        tap(&mut h, KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(KEY_A, true), (KEY_A, false)]);
    }

    #[test]
    fn a_prompt_with_its_middle_on_an_output_of_unknown_power_and_the_rest_kept_off_is_unseen() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let v = h.add_output("v", 800, 600, Some((800, 0)));
        let (_c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        h.state.set_output_power(&o, false);
        straddle(&mut h, &t, &v, &o);
        assert!(crate::wake::window_unseen(&h.state, t.id));
    }

    #[test]
    fn a_prompt_with_its_middle_on_an_output_that_has_not_presented_since_it_came_on_is_unseen() {
        let mut h = Harness::new();
        let (o, p) = two_monitors(&mut h);
        present(&mut h, &o);
        let (_c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        h.state.set_output_power(&o, false);
        straddle(&mut h, &t, &p, &o);
        assert!(crate::wake::window_unseen(&h.state, t.id));
        present(&mut h, &p);
        assert!(!crate::wake::window_unseen(&h.state, t.id));
        h.state.set_output_power(&p, false);
        present(&mut h, &p);
        h.state.set_output_power(&p, true);
        straddle(&mut h, &t, &p, &o);
        assert!(
            crate::wake::window_unseen(&h.state, t.id),
            "switched off, a flip landing late and on, it waits for a frame again"
        );
    }

    #[test]
    fn a_prompt_whose_output_a_client_switches_off_moves_to_one_that_is_on() {
        let mut h = Harness::new();
        let (o, p) = two_monitors(&mut h);
        let (mut c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        assert_eq!(h.state.fit_output(t.id), Some(p.clone()));
        h.state.set_output_power(&p, false);
        assert_eq!(h.state.fit_output(t.id), Some(o));
        tap(&mut h, KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(KEY_A, true), (KEY_A, false)]);
    }

    #[test]
    fn a_prompt_moved_onto_an_output_a_client_switches_off_before_it_showed_waits_for_it() {
        let mut h = Harness::new();
        let (o, p) = two_monitors(&mut h);
        let (mut c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        present(&mut h, &o);
        present(&mut h, &p);
        h.state.set_output_power(&p, false);
        assert_eq!(h.state.fit_output(t.id), Some(o.clone()));
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(crate::wake::awaits_picture(&h.state));
        tap(&mut h, KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, []);
    }

    #[test]
    fn a_placer_pass_leaves_no_prompt_on_an_output_a_client_keeps_off() {
        let mut h = Harness::new();
        let (o, p) = two_monitors(&mut h);
        let (_c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        h.state.set_output_power(&p, false);
        assert_eq!(h.state.fit_output(t.id), Some(o.clone()));
        let (r, to) = (h.state.win(t.id).unwrap().frame_rect(), output_rect(&p));
        h.state.move_to(t.id, to.loc.x + 100, r.y);
        assert_eq!(h.state.fit_output(t.id), Some(p));
        h.state.refit_maximized();
        assert_eq!(h.state.fit_output(t.id), Some(o));
    }

    #[test]
    fn a_consent_form_whose_output_a_client_switches_off_moves_to_one_that_is_on() {
        let mut h = Harness::new();
        let (o, p) = two_monitors(&mut h);
        open_location_prompt(&mut h);
        assert_eq!(h.state.dialogs.views[0].output, p);
        h.state.set_output_power(&p, false);
        assert_eq!(h.state.dialogs.views[0].output, o);
        arm(&mut h);
        tap(&mut h, KEY_ESC);
        assert!(h.state.dialogs.views.is_empty(), "Escape closes it");
    }

    /// Reprise's own screen-off doesn't make a prompt unseen; its lift handles the input.
    #[test]
    fn a_prompt_on_an_output_reprise_switched_off_is_not_unseen() {
        let mut h = Harness::new();
        monitor(&mut h);
        crate::idle::screen_off(&mut h.state);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        h.key(KEY_A, true);
        h.key(KEY_A, false);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(KEY_A, true), (KEY_A, false)]);
    }

    #[test]
    fn a_client_toggling_power_restarts_no_wait_for_a_prompt_in_sight_past_its_arm() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        present(&mut h, &o);
        crate::wake::age_shown(&mut h.state, CONSENT_ARM);
        let enters = c.side.enters;
        let toggle = |h: &mut Harness| {
            for _ in 0..3 {
                h.state.set_output_power(&o, false);
                h.state.set_output_power(&o, true);
                assert!(
                    !crate::wake::awaits_picture(&h.state),
                    "a power-on after a short off starts no wait"
                );
            }
        };
        toggle(&mut h);
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters, "nor re-arms the prompt");
        h.state.set_output_power(&o, false);
        crate::wake::age_client_off(&mut h.state, crate::wake::CLIENT_OFF_FLOOR);
        h.state.set_output_power(&o, true);
        assert!(
            crate::wake::awaits_picture(&h.state),
            "a power-on after 1 s off waits for the picture"
        );
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters + 1);
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(
            crate::wake::awaits_picture(&h.state),
            "a short off right after that re-arm waits"
        );
        present(&mut h, &o);
        crate::wake::age_shown(&mut h.state, CONSENT_ARM);
        toggle(&mut h);
    }

    #[test]
    fn short_client_offs_right_after_waits_keep_a_prompt_waiting_until_in_sight_past_its_arm() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        present(&mut h, &o);
        crate::wake::age_shown(&mut h.state, CONSENT_ARM);
        h.state.set_output_power(&o, false);
        crate::wake::age_client_off(&mut h.state, crate::wake::CLIENT_OFF_FLOOR);
        h.state.set_output_power(&o, true);
        let enters = c.side.enters;
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters + 1, "the wait's end re-armed it");
        for round in 2..4 {
            h.state.set_output_power(&o, false);
            h.state.set_output_power(&o, true);
            assert!(crate::wake::awaits_picture(&h.state), "short off {round}");
            present(&mut h, &o);
            h.roundtrip(&mut c);
            assert_eq!(
                c.side.enters,
                enters + round,
                "it arms again once the picture is back"
            );
        }
    }

    #[test]
    fn a_short_client_off_long_after_a_long_offs_wait_rearmed_a_prompt_lets_it_be() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (_c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        present(&mut h, &o);
        crate::wake::age_shown(&mut h.state, CONSENT_ARM);
        h.state.set_output_power(&o, false);
        crate::wake::age_client_off(&mut h.state, crate::wake::CLIENT_OFF_FLOOR);
        h.state.set_output_power(&o, true);
        present(&mut h, &o);
        crate::wake::age_shown(&mut h.state, CONSENT_ARM);
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(!crate::wake::awaits_picture(&h.state));
    }

    #[test]
    fn a_client_toggling_power_after_a_wait_a_short_off_started_waits_until_in_sight_past_the_arm()
    {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        present(&mut h, &o);
        crate::wake::age_shown(&mut h.state, CONSENT_ARM);
        h.state.set_output_power(&o, false);
        h.draw_self(&mut c, t, 0xff10_2030);
        h.state.set_output_power(&o, true);
        assert!(crate::wake::awaits_picture(&h.state));
        present(&mut h, &o);
        assert!(!crate::wake::awaits_picture(&h.state));
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(
            crate::wake::awaits_picture(&h.state),
            "right after the re-arm"
        );
        present(&mut h, &o);
        crate::wake::age_shown(&mut h.state, CONSENT_ARM);
        for _ in 0..3 {
            h.state.set_output_power(&o, false);
            h.state.set_output_power(&o, true);
            assert!(!crate::wake::awaits_picture(&h.state));
        }
    }

    #[test]
    fn a_prompt_shown_for_less_than_its_arm_before_a_short_client_off_waits_for_the_picture() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        present(&mut h, &o);
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(crate::wake::awaits_picture(&h.state));
        let enters = c.side.enters;
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.enters,
            enters + 1,
            "it arms once the picture is back"
        );
    }

    #[test]
    fn a_prompt_the_keyboard_returns_to_from_a_dialog_before_a_short_client_off_waits_for_it() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (_c, prompt) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        h.dispatch();
        let kb = h.state.seat.get_keyboard().unwrap();
        assert_eq!(kb.current_focus(), None, "the Run box has the keyboard");
        present(&mut h, &o);
        crate::wake::age_shown(&mut h.state, CONSENT_ARM);
        h.state.dismiss_dialog();
        h.dispatch();
        assert_eq!(h.state.focused, Some(prompt.id));
        assert!(kb.current_focus().is_some());
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(crate::wake::awaits_picture(&h.state));
    }

    #[test]
    fn a_prompt_that_takes_the_keyboard_in_the_frame_before_a_short_client_off_waits_for_it() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        present(&mut h, &o);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let changes = crate::wake::changes(&h.state, &o);
        crate::wake::queued(&mut h.state, &o, changes);
        crate::wake::rendered(&mut h.state, &o, true, false);
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(
            crate::wake::awaits_picture(&h.state),
            "the frame showing the prompt was never presented"
        );
        let enters = c.side.enters;
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.enters,
            enters + 1,
            "it arms once the picture is back"
        );
    }

    #[test]
    fn a_consent_form_that_opens_in_the_frame_before_a_short_client_off_waits_for_it() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        present(&mut h, &o);
        open_location_prompt(&mut h);
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(crate::wake::awaits_picture(&h.state));
    }

    #[test]
    fn a_prompt_window_drawing_a_new_request_during_a_short_client_off_waits_for_the_picture() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        present(&mut h, &o);
        h.state.set_output_power(&o, false);
        h.draw_self(&mut c, t, 0xff10_2030);
        h.state.set_output_power(&o, true);
        assert!(
            crate::wake::awaits_picture(&h.state),
            "the new request armed while nothing showed"
        );
        let enters = c.side.enters;
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.enters,
            enters + 1,
            "it arms once the picture is back"
        );
    }

    #[test]
    fn a_prompt_drawing_after_the_presented_frame_was_composed_waits_for_the_picture() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        present(&mut h, &o);
        let composed = crate::wake::changes(&h.state, &o);
        h.draw_self(&mut c, t, 0xff10_2030);
        crate::wake::queued(&mut h.state, &o, composed);
        crate::wake::rendered(&mut h.state, &o, true, false);
        crate::wake::presented(&mut h.state, &o);
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(crate::wake::awaits_picture(&h.state));
    }

    #[test]
    fn a_shown_prompt_that_takes_the_keyboard_in_the_frame_before_a_short_client_off_waits_for_it()
    {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (_c, editor) = window(&mut h, None, "org.example.Editor");
        let (_p, prompt) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        h.state.focus_window(editor.id);
        present(&mut h, &o);
        h.state.focus_window(prompt.id);
        assert_eq!(h.state.focused, Some(prompt.id));
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(crate::wake::awaits_picture(&h.state));
    }

    #[test]
    fn a_prompt_drawing_on_another_output_lets_a_short_client_off_pass() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let other = h.add_output("p", 800, 600, Some((800, 0)));
        h.state.test_power.push((other.clone(), true));
        let (mut c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        present(&mut h, &o);
        h.draw_self(&mut c, t, 0xff10_2030);
        h.state.set_output_power(&other, false);
        h.draw_self(&mut c, t, 0xff40_5060);
        h.state.set_output_power(&other, true);
        assert!(!crate::wake::awaits_picture(&h.state));
    }

    #[test]
    fn a_prompt_that_takes_the_keyboard_during_a_short_client_off_waits_for_the_picture() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        h.state.set_output_power(&o, false);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let enters = c.side.enters;
        h.state.set_output_power(&o, true);
        assert!(
            crate::wake::awaits_picture(&h.state),
            "the prompt armed while nothing showed"
        );
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.enters,
            enters + 1,
            "it arms again once the picture is back"
        );
    }

    #[test]
    fn a_short_client_off_during_a_wait_does_not_cut_it_short() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        crate::idle::screen_off(&mut h.state);
        tap(&mut h, KEY_A);
        assert!(crate::wake::awaits_picture(&h.state));
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&o, true);
        assert!(
            crate::wake::awaits_picture(&h.state),
            "the prompt re-armed in the dark, so the picture is awaited again"
        );
        h.roundtrip(&mut c);
        let enters = c.side.enters;
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters + 1);
    }

    #[test]
    fn a_wait_that_gains_an_output_as_its_frame_ends_it_waits_for_that_output_too() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let other = h.add_output("p", 800, 600, Some((800, 0)));
        h.state.test_power.push((other.clone(), false));
        crate::idle::screen_off(&mut h.state);
        input(&mut h, |s| {
            s.pointer_to((10.0, 10.0).into(), InputTime::now())
        });
        crate::wake::rendered(&mut h.state, &o, true, false);
        crate::wake::presented(&mut h.state, &o);
        h.state.set_output_power(&other, true);
        h.dispatch();
        assert!(
            crate::wake::awaits_picture(&h.state),
            "the output lit in the same turn is waited for"
        );
        present(&mut h, &other);
        assert!(!crate::wake::awaits_picture(&h.state));
    }

    #[test]
    fn a_virtual_pointer_gone_holding_a_button_lets_go_of_it() {
        use wayland_client::protocol::wl_pointer::ButtonState as Button;
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let (mut c, _) = window(&mut h, None, "org.example.Editor");
        let vp = c.virtual_pointer();
        vp.button(0, LEFT, Button::Pressed);
        vp.destroy();
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [(LEFT, true), (LEFT, false)]);
    }

    #[test]
    fn a_virtual_pointer_gone_mid_click_leaves_its_source_no_press_held() {
        use wayland_client::protocol::wl_pointer::ButtonState as Button;
        const RIGHT: u32 = 0x111;
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let (mut c, _) = window(&mut h, None, "org.example.Editor");
        let vp = c.virtual_pointer();
        crate::idle::screen_off(&mut h.state);
        vp.button(0, LEFT, Button::Pressed);
        vp.destroy();
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [], "the waking press is swallowed");
        let vp = c.virtual_pointer();
        vp.button(0, RIGHT, Button::Pressed);
        vp.button(0, RIGHT, Button::Released);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [(RIGHT, true), (RIGHT, false)]);
    }

    #[test]
    fn a_remote_viewer_gone_or_cut_off_mid_click_leaves_its_source_no_press_held() {
        use crate::remotekeys::Pointer;
        for revoked in [false, true] {
            let mut h = Harness::new();
            h.output("o", 800, 600);
            let (mut c, _) = window(&mut h, None, "org.example.Editor");
            let viewer = h.state.keys_create(None);
            crate::idle::screen_off(&mut h.state);
            h.state.keys_pointer(viewer, Pointer::Button(LEFT, true));
            match revoked {
                true => h.state.keys_revoke_all(),
                false => h.state.keys_destroy(viewer),
            }
            let viewer = h.state.keys_create(None);
            h.state.keys_key(viewer, KEY_A, true);
            h.state.keys_key(viewer, KEY_A, false);
            h.roundtrip(&mut c);
            assert_eq!(c.side.buttons, [], "revoked {revoked}: the waking press");
            assert_eq!(
                c.side.keys,
                [(KEY_A, true), (KEY_A, false)],
                "revoked {revoked}: the next viewer types"
            );
        }
    }

    #[test]
    fn a_box_tagged_or_given_a_parent_after_it_maps_hears_the_keyboard_again_after_a_wake() {
        type Late = fn(&mut Harness, &mut TestClient, &Toplevel, &Toplevel);
        let tag: Late = |h, _, _, t| h.state.set_tag(t.id, "device-prompt");
        let parent: Late = |h, c, main, t| {
            let owner = c.side.shells[main.shell].toplevel.clone();
            c.side.shells[t.shell].toplevel.set_parent(Some(&owner));
            h.roundtrip(c);
        };
        let nothing: Late = |_, _, _, _| {};
        let cases = [
            (TEST_BLUETOOTH_PID, "reprise.bluetooth", tag, false),
            (TEST_NETWORK_PID, "reprise.network", parent, false),
            (TEST_NETAGENT_PID, "reprise.netagent", nothing, true),
        ];
        for (pid, app_id, late, at_map) in cases {
            let mut h = Harness::new();
            let o = monitor(&mut h);
            let (mut c, main) = window(&mut h, Some(pid), app_id);
            let t = h.map_toplevel(&mut c, app_id, 200, 100);
            assert_eq!(h.state.focused, Some(t.id));
            let prompt = |h: &Harness| h.state.win(t.id).is_some_and(|w| w.prompt);
            assert_eq!(prompt(&h), at_map, "{app_id}: a prompt as it maps");
            late(&mut h, &mut c, &main, &t);
            assert!(prompt(&h), "{app_id}: a prompt from then on");
            h.roundtrip(&mut c);
            let enters = c.side.enters;
            crate::idle::screen_off(&mut h.state);
            tap(&mut h, KEY_A);
            present(&mut h, &o);
            h.roundtrip(&mut c);
            assert_eq!(c.side.enters, enters + 1, "{app_id}");
        }
    }

    #[test]
    fn a_prompt_with_a_popup_open_hears_the_keyboard_again_once_the_picture_is_back() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let popup = h.map_popup(&mut c, t, 80, 40);
        h.roundtrip(&mut c);
        c.side.focus_log.clear();
        crate::idle::screen_off(&mut h.state);
        tap(&mut h, KEY_A);
        assert!(
            crate::popupgrab::open(&h.state),
            "the popup holds the seat through the wake"
        );
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert!(!crate::popupgrab::open(&h.state), "the popup closes");
        let window = c.side.shells[t.shell].surface.clone();
        assert!(
            entered_afresh(&c.side.focus_log, &window, &[popup.popup]),
            "the prompt window leaves and enters after the popup closed"
        );
        assert_eq!(
            c.side.keyboard_focus,
            Some(window),
            "the prompt window keeps it"
        );
    }

    #[test]
    fn a_window_that_is_no_prompt_hears_no_leave_or_enter_on_a_wake() {
        let cases = [
            (None, "org.example.Editor"),
            (Some(TEST_NETWORK_PID), "reprise.network"),
        ];
        for (pid, app_id) in cases {
            let mut h = Harness::new();
            let o = monitor(&mut h);
            let (mut c, _) = window(&mut h, pid, app_id);
            let (enters, leaves) = (c.side.enters, c.side.leaves);
            crate::idle::screen_off(&mut h.state);
            tap(&mut h, KEY_A);
            present(&mut h, &o);
            h.roundtrip(&mut c);
            assert_eq!(
                (c.side.enters, c.side.leaves),
                (enters, leaves),
                "{app_id}: no focus change"
            );
        }
    }

    #[test]
    fn a_dialog_of_the_network_program_hears_the_keyboard_again_once_the_picture_is_back() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, main) = window(&mut h, Some(TEST_NETWORK_PID), "reprise.network");
        let key_box = h.map_dialog(&mut c, "reprise.network", Some(main), "", (300, 150));
        assert_eq!(h.state.focused, Some(key_box.id));
        h.roundtrip(&mut c);
        let enters = c.side.enters;
        crate::idle::screen_off(&mut h.state);
        tap(&mut h, KEY_A);
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters + 1);
    }

    #[test]
    fn a_prompt_takes_no_click_until_the_picture_is_back_then_hears_the_keyboard_again() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let enters = c.side.enters;
        crate::idle::screen_off(&mut h.state);
        tap(&mut h, KEY_A);
        click(&mut h);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.buttons,
            [],
            "a click before the picture is back is refused"
        );
        assert_eq!(c.side.enters, enters, "no enter before the picture is back");
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters + 1, "the keyboard enters it again");
        click(&mut h);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [(LEFT, true), (LEFT, false)]);
    }

    #[test]
    fn the_portals_file_chooser_waits_for_the_picture_whatever_its_app_id() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "org.example.Browser");
        let enters = c.side.enters;
        crate::idle::screen_off(&mut h.state);
        tap(&mut h, KEY_A);
        tap(&mut h, KEY_A);
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.keys,
            [],
            "keys before the picture is back are refused"
        );
        assert_eq!(c.side.enters, enters + 1);
    }

    #[test]
    fn the_location_prompt_refuses_a_click_until_its_wait_has_passed_after_the_picture_is_back() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        open_location_prompt(&mut h);
        arm(&mut h);
        crate::idle::screen_off(&mut h.state);
        let v = &h.state.dialogs.views[0];
        let at = Point::from((f64::from(v.x + 40), f64::from(v.y + 40)));
        input(&mut h, |s| s.pointer_to(at, InputTime::now()));
        assert!(
            h.state.consent_refuses_press(at),
            "a click while the screen is still dark answers nothing"
        );
        crate::wake::rendered(&mut h.state, &o, true, false);
        assert!(
            h.state.consent_refuses_press(at),
            "a frame drawn is not yet shown"
        );
        present(&mut h, &o);
        assert!(
            h.state.consent_refuses_press(at),
            "a click right after the picture is back answers nothing"
        );
        tap(&mut h, KEY_ESC);
        assert_eq!(h.state.dialogs.views.len(), 1, "nor does Escape");
        arm(&mut h);
        assert!(
            !h.state.consent_refuses_press(at),
            "a click after the wait answers it"
        );
    }

    #[test]
    fn the_wait_ends_at_its_deadline_and_outputs_joining_never_move_it() {
        let mut h = Harness::new();
        monitor(&mut h);
        let other = h.add_output("p", 800, 600, Some((800, 0)));
        h.state.test_power.push((other.clone(), false));
        open_location_prompt(&mut h);
        arm(&mut h);
        crate::idle::screen_off(&mut h.state);
        input(&mut h, |s| {
            s.pointer_to((10.0, 10.0).into(), InputTime::now())
        });
        let deadline = crate::wake::deadline(&h.state);
        assert!(deadline.is_some());
        h.state.set_output_power(&other, true);
        assert_eq!(
            crate::wake::deadline(&h.state),
            deadline,
            "a joining output adds no time"
        );
        crate::wake::end(&mut h.state);
        assert!(!crate::wake::awaits_picture(&h.state));
        let v = &h.state.dialogs.views[0];
        let at = Point::from((f64::from(v.x + 40), f64::from(v.y + 40)));
        assert!(
            h.state.consent_refuses_press(at),
            "the prompt's wait starts at the deadline"
        );
        arm(&mut h);
        assert!(!h.state.consent_refuses_press(at));
    }

    #[test]
    fn the_wait_ends_when_its_cap_timer_fires() {
        crate::wake::set_test_cap(std::time::Duration::from_millis(30));
        let mut h = Harness::new();
        monitor(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let enters = c.side.enters;
        crate::idle::screen_off(&mut h.state);
        tap(&mut h, KEY_A);
        assert!(crate::wake::awaits_picture(&h.state), "no picture yet");
        h.until("the cap timer ends the wait", |s| {
            !crate::wake::awaits_picture(s)
        });
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters + 1, "the prompt re-arms");
    }

    #[test]
    fn an_output_switched_off_mid_wait_leaves_it() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let other = h.add_output("p", 800, 600, Some((800, 0)));
        h.state.test_power.push((other.clone(), true));
        crate::idle::screen_off(&mut h.state);
        input(&mut h, |s| {
            s.pointer_to((10.0, 10.0).into(), InputTime::now())
        });
        present(&mut h, &o);
        assert!(
            crate::wake::awaits_picture(&h.state),
            "the second output has shown nothing"
        );
        h.state.set_output_power(&other, false);
        assert!(
            !crate::wake::awaits_picture(&h.state),
            "an output gone dark leaves the wait"
        );
    }

    #[test]
    fn the_location_prompt_waits_for_the_picture_when_the_session_comes_back() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        open_location_prompt(&mut h);
        arm(&mut h);
        crate::backend::pause_session(&mut h.state);
        crate::backend::activate_session(&mut h.state);
        let v = &h.state.dialogs.views[0];
        let at = Point::from((f64::from(v.x + 40), f64::from(v.y + 40)));
        assert!(h.state.consent_refuses_press(at), "nothing shows yet");
        present(&mut h, &o);
        assert!(
            h.state.consent_refuses_press(at),
            "the wait starts with the picture"
        );
        arm(&mut h);
        assert!(!h.state.consent_refuses_press(at));
    }

    #[test]
    fn the_location_prompt_takes_no_input_while_a_client_keeps_its_output_off() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        h.state.set_output_power(&o, false);
        crate::wake::age_client_off(&mut h.state, crate::wake::CLIENT_OFF_FLOOR);
        open_location_prompt(&mut h);
        arm(&mut h);
        let v = &h.state.dialogs.views[0];
        let at = Point::from((f64::from(v.x + 40), f64::from(v.y + 40)));
        assert!(h.state.consent_refuses_press(at));
        tap(&mut h, KEY_ESC);
        assert_eq!(h.state.dialogs.views.len(), 1, "Escape does nothing");
        h.state.set_output_power(&o, true);
        present(&mut h, &o);
        arm(&mut h);
        tap(&mut h, KEY_ESC);
        assert!(h.state.dialogs.views.is_empty());
    }
}
