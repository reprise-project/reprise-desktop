//! A wake: the input or power change that lifts the dark (the saver, the dim before the lock and
//! screen-off), the presses it swallows, and the prompts' wait for the picture after it. None of it
//! applies while the lock or the login screen is up ([`guarded`]).
//! - The press that lifts the dark only wakes the screen: it, any press from the same source while
//!   it is held, and their releases reach no client, no shell surface and no shortcut.
//! - A lift, a client powering an output on and a return to the seat each start an episode:
//!   prompts take no input until every output on has presented a frame, or [`PICTURE_CAP`] after it
//!   started, then start their arm delay again ([`State::rearm_consent`]).
//! - An output a client keeps off while another is on is no part of the dark, since input leaves it
//!   off. A prompt on it takes no input ([`unseen`]) and moves to one that is on ([`show_prompts`]).

use std::time::Duration;

use smithay::backend::input::AxisSource;
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;

use reprisescene::NodeId;

use crate::compositor::State;
use crate::inputproto::InputSource;
use crate::sessionlock::CoverWait;
use crate::window::WindowId;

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
    pub(crate) held: Vec<(InputSource, Press)>,
    picture: Option<Picture>,
    /// The outputs a client keeps switched off.
    client_off: Vec<Output>,
    /// Outputs that presented a frame since they were added or last came on.
    presenting: Vec<Output>,
    /// A re-arm moves the keyboard ([`rearming`]).
    rearming: bool,
}

/// One episode's wait for the picture.
struct Picture {
    wait: CoverWait<Output>,
    #[cfg(test)]
    deadline: std::time::Instant,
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
    let timer = crate::timers::once(&state.handle, PICTURE_CAP, |state| {
        if let Some(p) = state.wake.picture.as_mut() {
            p.timer = None;
            log::warn!("wake: no picture in time; prompts arm without it");
            end(state);
        }
    });
    state.wake.picture = Some(Picture {
        wait: CoverWait::new(on),
        #[cfg(test)]
        deadline: std::time::Instant::now() + PICTURE_CAP,
        timer: Some(timer),
        ending: false,
    });
    settle(state, false);
}

/// A client is about to switch `output` off.
pub fn client_off(state: &mut State, output: &Output) {
    if !state.wake.client_off.contains(output) {
        state.wake.client_off.push(output.clone());
    }
}

/// `output` came back on, whoever lit it.
pub fn output_on(state: &mut State, output: &Output) {
    state.wake.client_off.retain(|o| o != output);
}

/// The scene node of window `w`'s surface.
fn window_node(state: &State, w: WindowId) -> Option<NodeId> {
    let node = (state.win(w)).and_then(|x| state.scene.surface_node(x.wl_surface()));
    node.map(Into::into)
}

/// Whether prompt `node` shows on an output a client keeps off with its middle on no output that is
/// on and presented since it came on; one of unknown power (a virtual output) never counts.
pub fn unseen(state: &State, node: Option<NodeId>) -> bool {
    let Some(node) = node else {
        return false;
    };
    let outputs = state.scene.outputs_of(node);
    let held_off = |o: &Output| {
        crate::backend::output_power(state, o) == Some(false) && state.wake.client_off.contains(o)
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
            && reprisescene::output_rect(o).contains(middle)
    })
}

/// [`unseen`] for window `w`.
pub fn window_unseen(state: &State, w: WindowId) -> bool {
    unseen(state, window_node(state, w))
}

/// A desk output that is on for a prompt to move to: one that presented a frame since it came on
/// before one that didn't, and the pointer's before the rest.
pub fn lit_output(state: &State) -> Option<Output> {
    let pointed = state.pointer_output();
    let lit = (state.carry_outputs().into_iter())
        .filter(|o| crate::backend::output_power(state, o) == Some(true));
    // Reversed, so a tie goes to the first.
    let rank = |o: &Output| (state.wake.presenting.contains(o), Some(o) == pointed.as_ref());
    lit.rev().max_by_key(rank)
}

/// A client switched an output off, or a placer pass ran: each prompt window and consent form
/// [`unseen`] where it is moves to a lit output ([`show_prompt`]).
pub fn show_prompts(state: &mut State) {
    let prompts: Vec<WindowId> =
        (state.windows.iter().map(|x| x.id)).filter(|&w| state.prompt_window(w)).collect();
    for w in prompts {
        show_prompt(state, w);
    }
    state.show_consent_forms();
}

/// Prompt window `w` mapped, took the keyboard or lost its output: [`unseen`] there, it moves to a
/// lit output.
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
    // Placed anew, as a user move places it: the placer won't take it back home.
    if let Some(win) = state.win_mut(w)
        && win.frame_rect() != before
    {
        win.way = None;
    }
}

/// The keyboard entered window `w`, unless a re-arm moved it ([`rearming`]): a prompt goes where it
/// is seen.
pub fn entered(state: &mut State, w: WindowId) {
    if !state.wake.rearming && state.prompt_window(w) {
        // Smithay calls this with the keyboard locked; the move waits for the loop.
        state.insert_idle_woken(move |state| show_prompt(state, w));
    }
}

/// Whether a re-arm is moving the keyboard ([`rearming`]).
pub fn is_rearming(state: &State) -> bool {
    state.wake.rearming
}

/// Runs `f`, a re-arm's keyboard leave and enter.
pub fn rearming(state: &mut State, f: impl FnOnce(&mut State)) {
    let was = std::mem::replace(&mut state.wake.rearming, true);
    f(state);
    state.wake.rearming = was;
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
pub fn deadline(state: &State) -> Option<std::time::Instant> {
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
    (state.wake.client_off).retain(|o| live.contains(o));
    (state.wake.presenting).retain(|o| live.contains(o));
    let Some(p) = state.wake.picture.as_mut() else {
        return;
    };
    p.wait.retain(|o| live.contains(o));
    settle(state, false);
}

#[cfg(test)]
mod tests {
    use crate::harness::keys::*;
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
        assert!(c.side.motions > motions, "the waking motion reaches the window");
        click(&mut h);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [(LEFT, true), (LEFT, false)]);
    }

    #[test]
    fn a_finger_that_wakes_the_screen_reaches_nothing() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        h.add_touchscreen();
        let (mut c, t) = h.client("org.example.Editor", 300, 150);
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
        assert_eq!(c.side.buttons, [(LEFT, true), (LEFT, false)], "only the second click");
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
    fn a_press_only_lights_outputs_a_client_switched_off_once_none_is_lit() {
        let mut h = Harness::new();
        let (o, p) = two_monitors(&mut h);
        let (mut c, _) = window(&mut h, None, "org.example.Editor");
        let mut click_in = |h: &mut Harness| {
            click(h);
            h.roundtrip(&mut c);
            let power = |o| crate::backend::output_power(&h.state, o).unwrap();
            (std::mem::take(&mut c.side.buttons).len(), power(&o), power(&p))
        };
        h.state.set_output_power(&o, false);
        assert_eq!(click_in(&mut h), (2, false, true), "somebody works on the other one");
        h.state.set_output_power(&p, false);
        assert_eq!(click_in(&mut h), (0, true, true));
        assert_eq!(click_in(&mut h), (2, true, true));
    }

    #[test]
    fn an_output_a_client_switched_off_beside_a_lit_one_is_no_dark_to_rearm_for() {
        let mut h = Harness::new();
        let (o, _) = two_monitors(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let enters = c.side.enters;
        h.state.set_output_power(&o, false);
        input(&mut h, |s| s.pointer_to((10.0, 10.0).into(), InputTime::now()));
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters, "motion re-arms nothing");
        h.state.set_output_power(&o, true);
        h.roundtrip(&mut c);
        assert!(crate::wake::awaits_picture(&h.state), "the picture is awaited");
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters + 1, "the prompt hears the keyboard once");
    }

    #[test]
    fn a_prompt_shown_only_on_outputs_a_client_keeps_off_takes_no_input() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let other = h.add_output("p", 800, 600, Some((800, 0)));
        h.state.test_power.push((other.clone(), true));
        h.add_output("virtual", 800, 600, Some((1600, 0)));
        h.state.set_output_power(&o, false);
        h.state.set_output_power(&other, false);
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
        h.pointer_to(1200.0, 300.0);
        open_location_prompt(&mut h);
        assert_eq!(h.state.dialogs.views[0].output, o);
        arm(&mut h);
        tap(&mut h, KEY_ESC);
        assert!(h.state.dialogs.views.is_empty(), "Escape closes it");
    }

    /// Outputs `o` and `p` side by side, both on, and the pointer on `p`.
    fn two_monitors(h: &mut Harness) -> (Output, Output) {
        let o = monitor(h);
        let p = h.add_output("p", 800, 600, Some((800, 0)));
        h.state.test_power.push((p.clone(), true));
        let r = reprisescene::output_rect(&p);
        h.pointer_to(f64::from(r.loc.x + 400), 300.0);
        (o, p)
    }

    /// Moves window `t` across the edge of side-by-side outputs `mostly` and `sliver` so 20 pixels
    /// of its frame lie on `sliver` and the rest on `mostly`.
    fn straddle(h: &mut Harness, t: &Toplevel, mostly: &Output, sliver: &Output) {
        let r = h.state.win(t.id).unwrap().frame_rect();
        let m = reprisescene::output_rect(mostly);
        let x = match m.loc.x < reprisescene::output_rect(sliver).loc.x {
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
        let (r, to) = (h.state.win(t.id).unwrap().frame_rect(), reprisescene::output_rect(&p));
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
        h.tap_key(KEY_A);
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(KEY_A, true), (KEY_A, false)]);
    }

    #[test]
    fn a_prompt_that_takes_the_keyboard_while_a_client_keeps_its_output_off_waits_for_the_picture()
    {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        h.state.set_output_power(&o, false);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let enters = c.side.enters;
        h.state.set_output_power(&o, true);
        assert!(crate::wake::awaits_picture(&h.state), "the prompt armed while nothing showed");
        present(&mut h, &o);
        h.roundtrip(&mut c);
        assert_eq!(c.side.enters, enters + 1, "it arms again once the picture is back");
    }

    #[test]
    fn a_client_off_during_a_wait_does_not_cut_it_short() {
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
        input(&mut h, |s| s.pointer_to((10.0, 10.0).into(), InputTime::now()));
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
        let vp = c.virtual_pointer(None);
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
        let vp = c.virtual_pointer(None);
        crate::idle::screen_off(&mut h.state);
        vp.button(0, LEFT, Button::Pressed);
        vp.destroy();
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [], "the waking press is swallowed");
        let vp = c.virtual_pointer(None);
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
        let alone: Late = |h, _, _, t| h.state.set_tag(t.id, "fixed-dialog");
        let nothing: Late = |_, _, _, _| {};
        let cases = [
            (TEST_BLUETOOTH_PID, "reprise.bluetooth", tag, false),
            (TEST_NETWORK_PID, "reprise.network", parent, false),
            (TEST_NETAGENT_PID, "reprise.netagent", nothing, true),
            (TEST_NETWORK_PID, "reprise.network", alone, false),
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
        for grabs in [true, false] {
            let mut h = Harness::new();
            let o = monitor(&mut h);
            let (mut c, t) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
            let popup = match grabs {
                true => h.map_popup(&mut c, t, 80, 40),
                false => h.map_popup_ungrabbed(&mut c, t, (80, 40)),
            };
            h.roundtrip(&mut c);
            c.side.focus_log.clear();
            crate::idle::screen_off(&mut h.state);
            tap(&mut h, KEY_A);
            assert_eq!(crate::popupgrab::open(&h.state), grabs, "held through the wake");
            assert!(c.side.popups_done.is_empty(), "open through the wake");
            present(&mut h, &o);
            h.roundtrip(&mut c);
            assert!(!crate::popupgrab::open(&h.state), "the popup closes");
            let window = c.side.shells[t.shell].surface.clone();
            assert!(
                entered_afresh(&c.side.focus_log, &window, &[popup.popup]),
                "grabs {grabs}: the prompt window leaves and enters after the popup closed"
            );
            assert_eq!(c.side.keyboard_focus, Some(window), "the prompt window keeps it");
        }
    }

    #[test]
    fn a_window_that_is_no_prompt_hears_no_leave_or_enter_on_a_wake() {
        let cases = [(None, "org.example.Editor"), (Some(TEST_NETWORK_PID), "reprise.network")];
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
        assert_eq!(c.side.buttons, [], "a click before the picture is back is refused");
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
        assert_eq!(c.side.keys, [], "keys before the picture is back are refused");
        assert_eq!(c.side.enters, enters + 1);
    }

    #[test]
    fn the_location_prompt_refuses_a_click_until_its_wait_has_passed_after_the_picture_is_back() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        let mut asked = crate::tray::Notification::new(7, "Dock".into(), String::new());
        (asked.pid, asked.consent) = (Some(crate::mapfocus::TEST_DRIVES_PID), true);
        crate::notifyview::show(&mut h.state, asked);
        crate::harness::clock::advance(reprisekit::controls::form::CONSENT_ARM);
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
        assert!(h.state.consent_refuses_answer(7), "nor one on a permission asked in a balloon");
        crate::wake::rendered(&mut h.state, &o, true, false);
        assert!(h.state.consent_refuses_press(at), "a frame drawn is not yet shown");
        present(&mut h, &o);
        assert!(
            h.state.consent_refuses_press(at),
            "a click right after the picture is back answers nothing"
        );
        assert!(h.state.consent_refuses_answer(7), "nor in the balloon");
        tap(&mut h, KEY_ESC);
        assert_eq!(h.state.dialogs.views.len(), 1, "nor does Escape");
        crate::harness::clock::advance(reprisekit::controls::form::CONSENT_ARM);
        arm(&mut h);
        assert!(!h.state.consent_refuses_press(at), "a click after the wait answers it");
        assert!(!h.state.consent_refuses_answer(7));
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
        input(&mut h, |s| s.pointer_to((10.0, 10.0).into(), InputTime::now()));
        let deadline = crate::wake::deadline(&h.state);
        assert!(deadline.is_some());
        h.state.set_output_power(&other, true);
        assert_eq!(crate::wake::deadline(&h.state), deadline, "a joining output adds no time");
        crate::wake::end(&mut h.state);
        assert!(!crate::wake::awaits_picture(&h.state));
        let v = &h.state.dialogs.views[0];
        let at = Point::from((f64::from(v.x + 40), f64::from(v.y + 40)));
        assert!(h.state.consent_refuses_press(at), "the prompt's wait starts at the deadline");
        arm(&mut h);
        assert!(!h.state.consent_refuses_press(at));
    }

    #[test]
    fn the_wait_ends_when_its_cap_timer_fires() {
        let mut h = Harness::new();
        monitor(&mut h);
        let (mut c, _) = window(&mut h, Some(TEST_PROMPT_PID), "reprise.polkit");
        let enters = c.side.enters;
        crate::idle::screen_off(&mut h.state);
        tap(&mut h, KEY_A);
        assert!(crate::wake::awaits_picture(&h.state), "no picture yet");
        crate::harness::clock::advance(crate::wake::PICTURE_CAP);
        h.dispatch();
        assert!(!crate::wake::awaits_picture(&h.state), "the cap timer ends the wait");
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
        input(&mut h, |s| s.pointer_to((10.0, 10.0).into(), InputTime::now()));
        present(&mut h, &o);
        assert!(crate::wake::awaits_picture(&h.state), "the second output has shown nothing");
        h.state.set_output_power(&other, false);
        assert!(!crate::wake::awaits_picture(&h.state), "an output gone dark leaves the wait");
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
        assert!(h.state.consent_refuses_press(at), "the wait starts with the picture");
        arm(&mut h);
        assert!(!h.state.consent_refuses_press(at));
    }

    #[test]
    fn the_location_prompt_takes_no_input_while_a_client_keeps_its_output_off() {
        let mut h = Harness::new();
        let o = monitor(&mut h);
        h.state.set_output_power(&o, false);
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
