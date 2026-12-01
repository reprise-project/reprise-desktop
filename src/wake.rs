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
//! - A lift, a client powering an output on and a return to the seat each start an episode:
//!   prompts ([`State::prompt_window`] and the compositor's consent forms) take no input until
//!   every output on has presented a frame, or [`PICTURE_CAP`] after the episode started, then
//!   start their arm delay again ([`State::rearm_consent`]). Outputs joining an episode never
//!   move its deadline; one switched off or removed leaves it.

use std::time::{Duration, Instant};

use smithay::backend::input::AxisSource;
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::compositor::State;
use crate::inputproto::InputSource;
use crate::sessionlock::CoverWait;

/// How long after an episode starts prompts arm without a picture.
pub const PICTURE_CAP: Duration = Duration::from_secs(5);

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
    held: Vec<(InputSource, Press)>,
    picture: Option<Picture>,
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
    let deadline = Instant::now() + PICTURE_CAP;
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
    let timer = timer
        .map_err(|e| log::warn!("wake timer: {}", e.error))
        .ok();
    state.wake.picture = Some(Picture {
        wait: CoverWait::new(on),
        #[cfg(test)]
        deadline,
        timer,
        ending: false,
    });
    settle(state, false);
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
        if state.wake.picture.as_ref().is_some_and(|p| p.ending) {
            end(state);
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
    if !state.desktop_locked() {
        state.rearm_consent();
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
    let Some(p) = state.wake.picture.as_mut() else {
        return;
    };
    p.wait.presented(output);
    settle(state, true);
}

/// `output` went dark or away: there is no picture to wait for on it.
pub fn output_off(state: &mut State, output: &Output) {
    let Some(p) = state.wake.picture.as_mut() else {
        return;
    };
    p.wait.forget(output);
    settle(state, false);
}

pub fn outputs_changed(state: &mut State) {
    let live: Vec<Output> = state.scene.outputs().to_vec();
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
    use crate::consent::tests::{arm, open_location_prompt};
    use crate::harness::{Harness, TestClient, Toplevel};
    use crate::inputproto::InputSource;
    use crate::mapfocus::{TEST_NETWORK_PID, TEST_PROMPT_PID};
    use crate::outputpower::OutputPowerHandler;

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
        input(h, |s| {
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
        crate::saverview::start(&mut h.state, reprisekit::saver::Kind::Blank, false);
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
    fn outputs_a_client_switched_off_are_no_dark_to_swallow_or_rearm_for() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let enters = c.side.enters;
        h.state.set_output_power(&o, false);
        click(&mut h);
        input(&mut h, |s| {
            s.pointer_to((10.0, 10.0).into(), InputTime::now())
        });
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters, "motion re-arms nothing");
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
        assert_eq!(
            c.side.buttons,
            [(LEFT, true), (LEFT, false)],
            "the click landed"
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
}
