//! The seat's keys for a screen reader's keyboard monitor (`reprisebus::keymonitor`), asked from
//! `State::route_key`. Private keys go on as if no monitor ran, and a key pressed then is not
//! reported at its release either. A grab never takes the keys Reprise keeps
//! (`keyroute::outranks_reader`).

use reprisebus::keymonitor::{Heard, Key, KeyMonitor, Verdict};
use smithay::input::keyboard::Keycode;

use crate::compositor::State;
use crate::keyroute::KeyPress;
use crate::keys::{MOD_ALT, MOD_CTRL, MOD_LOGO};
use crate::window::Window;

pub const ADMIN_PROMPT: &str = "reprise.polkit";
const NETWORK_PROMPT: &str = "reprise.netagent";

/// Of the keyring, GnuPG, ssh-agent and the KDE wallet, by program file name
/// (`config::prompt_matches`).
const SECRET_PROGRAMS: &[&str] = &[
    "gcr-prompter",
    "pinentry-gnome3",
    "pinentry-gtk",
    "pinentry-gtk-2",
    "pinentry-qt",
    "pinentry-qt5",
    "pinentry-fltk",
    "ksshaskpass",
    "ssh-askpass",
    "gnome-ssh-askpass",
    "x11-ssh-askpass",
    "ksecretd",
    "kwalletd5",
    "kwalletd6",
];

pub fn setup(state: &mut State) {
    state.access.monitor = Some(KeyMonitor::spawn(None));
}

/// `mods` is the X modifier mask before the key.
pub fn key(state: &State, code: Keycode, k: &KeyPress, mods: u32, time: u32) -> Verdict {
    let Some(monitor) = &state.access.monitor else {
        return Verdict::Pass;
    };
    let keysym = k.syms.first().copied().unwrap_or(0);
    let unichar = crate::keys::key_char(keysym).filter(|c| !c.is_control());
    let prompt = secret_prompt(state);
    let key = Key {
        pressed: k.pressed,
        keysym,
        mods,
        keycode: code.raw(),
        unichar: unichar.map_or(0, u32::from),
        time_ms: time,
        person: state.inputproto.source.is_person(),
        heard: match prompt {
            Some(_) => Heard::AsCommand,
            None if types_text(keysym, mods) && types_password(state) => Heard::ByGrab,
            None => Heard::ByAll,
        },
    };
    let elsewhere = state.key_input.inhibit.active() || state.inputproto.gated();
    // A program that held the reader's key down would make commands of the password.
    let shut = prompt.is_some_and(|p| p == Prompt::Other || !key.person);
    if crate::access::keys_private(state) || elsewhere || shut {
        monitor.withheld();
        return Verdict::Pass;
    }
    if !monitor.listening() {
        return Verdict::Pass;
    }
    monitor.key(key, state.config.keyboard.repeat_delay.max(0) as u32)
}

/// Taken by the console's lock in lock mode: private, so its release is never reported either, even
/// once unlock hands the keyboard back.
pub fn console_key(state: &State) {
    state.access.key_withheld();
    if let Some(monitor) = &state.access.monitor {
        monitor.withheld();
    }
}

/// Whether the key types a letter or helps to pick one, as Shift does.
pub fn types_text(keysym: u32, mods: u32) -> bool {
    mods & (MOD_CTRL | MOD_ALT | MOD_LOGO) == 0
        && (reprisekit::compose::makes_text(keysym) || reprisebus::keymonitor::picks_letter(keysym))
}

/// A box of Reprise's own counts whole, as the mark of its field comes only with a picture.
fn types_password(state: &State) -> bool {
    state.client_takes_password()
        || window_with_keys(state).is_some_and(|w| state.is_password_box(w))
}

/// The window with the keyboard, also while a menu of it has it.
fn window_with_keys(state: &State) -> Option<&Window> {
    let surface = state.client_hearing_keys()?;
    state.win(state.window_for_surface_or_popup(&surface)?)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prompt {
    /// The administrator's password box, where a reader hears its commands ([`Heard::AsCommand`]).
    Administrator,
    Other,
}

/// The password prompt with the keyboard. Matching only hides the matching program's own keys, so
/// a program passing as a prompt gains nothing.
fn secret_prompt(state: &State) -> Option<Prompt> {
    let surface = state.client_hearing_keys()?;
    let window = window_with_keys(state);
    match window.map(|w| w.app_id()).as_deref() {
        Some(ADMIN_PROMPT) => return Some(Prompt::Administrator),
        Some(NETWORK_PROMPT) => return Some(Prompt::Other),
        _ => {}
    }
    let pid = match window {
        Some(w) => state.client_pid(w.id),
        None => state.surface_pid(&surface),
    };
    let listed = SECRET_PROGRAMS
        .iter()
        .copied()
        .chain(state.config.focus.prompts.iter().map(String::as_str));
    pid.filter(|&pid| crate::mapfocus::runs_listed_prompt(pid, listed)).map(|_| Prompt::Other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::keys::*;
    use crate::harness::{Harness, TestClient};
    use crate::inputproto::InputSource;
    use reprisebus::keymonitor::{Grabs, Report};
    use reprisebus::mutex::lock;
    use smithay::backend::input::InputTime;
    use std::sync::mpsc::Receiver;
    use std::sync::{Arc, Mutex};
    use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
        ContentHint, ContentPurpose,
    };

    const XK_S: u32 = 0x73;
    const XK_INSERT: u32 = 0xff63;
    const CTRL: u32 = 4;

    /// The reader watches every key and grabs Insert as its key and Ctrl+S.
    fn reader_over(app_id: &str) -> (Harness, TestClient, Arc<Mutex<Grabs>>, Receiver<Report>) {
        let mut h = Harness::new();
        h.output("eDP-1", 1920, 1080);
        let (mut c, _) = h.client(app_id, 400, 300);
        h.roundtrip(&mut c);
        let (monitor, grabs, reports) = KeyMonitor::detached();
        lock(&grabs).watch(":1.7", true);
        (lock(&grabs).set_key_grabs(":1.7", vec![XK_INSERT], vec![(XK_S, CTRL)])).unwrap();
        h.state.access.monitor = Some(monitor);
        (h, c, grabs, reports)
    }

    fn keys(h: &mut Harness, keys: &[(u32, bool)]) {
        for &(code, pressed) in keys {
            h.key(code, pressed);
        }
    }

    fn heard(reports: &Receiver<Report>) -> Vec<(u32, bool)> {
        (reports.try_iter()).map(|r| (r.key.keycode - 8, r.key.pressed)).collect()
    }

    #[test]
    fn a_readers_chord_reaches_no_program_and_plain_typing_does() {
        let (mut h, mut c, _grabs, reports) = reader_over("notepad");
        let typed = [
            (KEY_LEFTCTRL, true),
            (KEY_S, true),
            (KEY_S, false),
            (KEY_LEFTCTRL, false),
            (KEY_S, true),
            (KEY_S, false),
        ];
        keys(&mut h, &typed);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.keys,
            [(KEY_LEFTCTRL, true), (KEY_LEFTCTRL, false), (KEY_S, true), (KEY_S, false)],
            "Ctrl reaches the window, Ctrl+S does not, a plain s does"
        );
        assert_eq!(heard(&reports), typed);
    }

    #[test]
    fn the_readers_key_reaches_a_program_only_pressed_twice() {
        let (mut h, mut c, _grabs, _reports) = reader_over("notepad");
        keys(&mut h, &[(KEY_INSERT, true), (KEY_S, true), (KEY_S, false), (KEY_INSERT, false)]);
        h.roundtrip(&mut c);
        assert!(c.side.keys.is_empty(), "Insert+S reaches nothing: {:?}", c.side.keys);
        keys(
            &mut h,
            &[(KEY_INSERT, true), (KEY_INSERT, false), (KEY_INSERT, true), (KEY_INSERT, false)],
        );
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(KEY_INSERT, true), (KEY_INSERT, false)]);
    }

    #[test]
    fn a_latched_modifier_goes_to_the_key_pressed_with_the_readers_key() {
        let (mut h, _c, _grabs, reports) = reader_over("notepad");
        h.state.config.accessibility.sticky_keys = true;
        h.state.aids_configured();
        h.tap_key(KEY_LEFTCTRL);
        keys(&mut h, &[(KEY_INSERT, true), (KEY_S, true), (KEY_S, false), (KEY_INSERT, false)]);
        h.tap_key(KEY_S);
        let s = |r: &Report| r.key.keycode - 8 == KEY_S && r.key.pressed;
        let mods: Vec<u32> = reports.try_iter().filter(s).map(|r| r.key.mods).collect();
        assert_eq!(mods, [CTRL, 0]);
    }

    #[test]
    fn a_key_for_the_lock_a_window_with_the_shortcuts_or_a_capture_is_not_reported_or_grabbed() {
        for keys_go_to in ["the lock", "a window with the shortcuts", "a capture"] {
            let (mut h, mut c, _grabs, reports) = reader_over("notepad");
            let chord = crate::keyboard::key_press(vec![XK_S], CTRL, true);
            let code = Keycode::new(KEY_S + 8);
            assert_eq!(key(&h.state, code, &chord, CTRL, 0), Verdict::Grabbed);
            assert_eq!(reports.try_iter().count(), 1);
            match keys_go_to {
                "the lock" => crate::lockview::lock(&mut h.state),
                "a capture" => {
                    let capture = h.state.inputproto.capture.next_id();
                    h.state.inputproto.capture.active =
                        Some(crate::inputcapture::Active { capture, activation_id: 1 });
                }
                _ => {
                    let game = h.map_toplevel(&mut c, "game", 300, 200);
                    c.inhibit_shortcuts(game);
                    h.roundtrip(&mut c);
                }
            }
            assert_eq!(key(&h.state, code, &chord, CTRL, 10), Verdict::Pass, "{keys_go_to}");
            keys(&mut h, &[(KEY_S, true), (KEY_S, false)]);
            assert_eq!(heard(&reports), [], "{keys_go_to}");
        }
    }

    #[test]
    fn a_key_held_through_unlock_is_not_reported_at_its_release() {
        let (mut h, _c, _grabs, reports) = reader_over("notepad");
        crate::lockview::lock(&mut h.state);
        keys(&mut h, &[(KEY_S, true), (KEY_ENTER, true)]);
        crate::lockview::unlock(&mut h.state);
        assert!(!h.state.desktop_locked());
        keys(&mut h, &[(KEY_S, false), (KEY_ENTER, false)]);
        assert_eq!(heard(&reports), [], "no release of a key typed into the lock");
        keys(&mut h, &[(KEY_S, true), (KEY_S, false)]);
        assert_eq!(heard(&reports), [(KEY_S, true), (KEY_S, false)]);
    }

    #[test]
    fn a_key_held_as_a_password_prompt_closes_is_not_reported_at_its_release() {
        let (mut h, mut c, _grabs, reports) = reader_over("notepad");
        let mut agent = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut agent, "reprise.polkit", 300, 200);
        h.roundtrip(&mut agent);
        assert!(secret_prompt(&h.state).is_some(), "the prompt has the keyboard");
        keys(&mut h, &[(KEY_S, true), (KEY_ENTER, true)]);
        agent.destroy(prompt);
        h.roundtrip(&mut agent);
        h.roundtrip(&mut c);
        assert!(secret_prompt(&h.state).is_none(), "the keyboard is back in notepad");
        keys(&mut h, &[(KEY_S, false), (KEY_ENTER, false)]);
        assert_eq!(heard(&reports), [], "no release of a key typed into the prompt");
        keys(&mut h, &[(KEY_S, true), (KEY_S, false)]);
        assert_eq!(heard(&reports), [(KEY_S, true), (KEY_S, false)]);
    }

    #[test]
    fn in_a_password_prompt_nothing_typed_is_reported_or_grabbed() {
        for (prompt, menu) in
            [ADMIN_PROMPT, NETWORK_PROMPT].into_iter().flat_map(|p| [(p, false), (p, true)])
        {
            let (mut h, mut c, grabs, reports) = reader_over(prompt);
            if menu {
                let t = h.map_toplevel(&mut c, prompt, 400, 300);
                h.map_popup(&mut c, t, 100, 100);
            }
            {
                let mut g = lock(&grabs);
                let printable =
                    (0x20..0x7f).flat_map(|sym| [(sym, 0), (sym, 1), (sym, 16), (sym, 17)]);
                g.set_key_grabs(":1.7", vec![0xffe1, XK_INSERT], printable.collect()).unwrap();
                g.grab_all(":1.7", true);
            }
            let typed = [
                (KEY_LEFTSHIFT, true),
                (KEY_S, true),
                (KEY_S, false),
                (KEY_LEFTSHIFT, false),
                (KEY_LEFTCTRL, true),
                (KEY_S, true),
                (KEY_S, false),
                (KEY_LEFTCTRL, false),
            ];
            keys(&mut h, &typed);
            h.roundtrip(&mut c);
            assert_eq!(c.side.keys, typed, "{prompt} gets every key, menu: {menu}");
            assert!(reports.try_recv().is_err(), "the reader hears none in {prompt}, menu: {menu}");
        }
    }

    #[derive(Clone, Copy)]
    enum Step {
        Opens,
        Closes,
        Person(u32, bool),
        /// Over a virtual keyboard.
        Program(u32, bool),
        /// Over a RemoteDesktop session.
        App(u32, bool),
    }

    #[test]
    fn a_key_in_the_administrators_box_goes_to_the_reader_as_its_command_or_to_the_box() {
        use Step::{App, Closes, Opens, Person, Program};
        const DOWN: bool = true;
        const UP: bool = false;
        const INSERT: u32 = KEY_INSERT;
        let command = |by| {
            [Person(by, DOWN), Person(KEY_A, DOWN), Person(KEY_A, UP), Person(by, UP)].to_vec()
        };
        let boxed = |steps: &[Step]| [&[Opens][..], steps].concat();
        let taps = [Person(INSERT, DOWN), Person(INSERT, UP)];
        let crossed = [
            [Person(INSERT, DOWN), Person(KEY_A, DOWN), Person(INSERT, UP)],
            [Person(KEY_S, DOWN), Person(KEY_A, UP), Person(KEY_S, UP)],
        ];
        let [held, a, a_up, up] = command(INSERT)[..] else { unreachable!() };
        let [s, s_up] = [Person(KEY_S, DOWN), Person(KEY_S, UP)];
        for (what, prompt, steps, told) in [
            ("a command", ADMIN_PROMPT, boxed(&command(INSERT)), &[1, 2, 3, 4][..]),
            ("a letter after it", ADMIN_PROMPT, boxed(&crossed.concat()), &[1, 2, 3, 5]),
            (
                "the reader's key twice",
                ADMIN_PROMPT,
                boxed(&[&taps[..], &command(INSERT)].concat()),
                &[1, 2],
            ),
            ("held since before", ADMIN_PROMPT, vec![held, Opens, a, a_up, up], &[0, 4]),
            (
                "held by a program",
                ADMIN_PROMPT,
                boxed(&[Program(INSERT, DOWN), a, a_up, Program(INSERT, UP)]),
                &[],
            ),
            ("not the reader's key", ADMIN_PROMPT, boxed(&command(KEY_CAPSLOCK)), &[]),
            ("another prompt", NETWORK_PROMPT, boxed(&command(INSERT)), &[]),
            ("a program's release", ADMIN_PROMPT, boxed(&[s, Program(KEY_S, UP), s_up]), &[]),
            (
                "an app's tap",
                ADMIN_PROMPT,
                boxed(&[s, App(KEY_S, DOWN), App(KEY_S, UP), s_up]),
                &[],
            ),
            (
                "an app's press as the box closes",
                ADMIN_PROMPT,
                boxed(&[s, Closes, App(KEY_S, DOWN), s_up]),
                &[3],
            ),
            ("two keyboards", ADMIN_PROMPT, boxed(&[s, s, s_up, s_up]), &[]),
            (
                "a command's letter, then typed on another keyboard",
                ADMIN_PROMPT,
                vec![held, s, Opens, s, s_up, s_up, up],
                &[0, 1, 6],
            ),
            ("a letter held since before", ADMIN_PROMPT, vec![s, Opens, s_up], &[0]),
        ] {
            let (mut h, _c, grabs, reports) = reader_over("notepad");
            let mut agent = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
            let mut program = h.connect();
            let vk = program.virtual_keyboard();
            let (mut open, mut to_reader, mut to_box) = (None, vec![], vec![]);
            let mut down = std::collections::HashSet::new();
            for (i, step) in steps.into_iter().enumerate() {
                match step {
                    Opens => {
                        lock(&grabs).grab_all(":1.7", true);
                        let prompt = h.map_toplevel(&mut agent, prompt, 300, 200);
                        // It opens without the keyboard after a key in another window.
                        h.state.focus_window(prompt.id);
                        assert!(secret_prompt(&h.state).is_some(), "{what}");
                        open = Some(prompt);
                    }
                    Closes => {
                        agent.destroy(open.take().expect("the box"));
                        h.roundtrip(&mut agent);
                    }
                    Person(code, pressed) => h.key(code, pressed),
                    Program(code, pressed) => {
                        program.vk_key(vk, code, pressed);
                        h.roundtrip(&mut program);
                    }
                    App(code, pressed) => h.from(InputSource::App, |s| {
                        s.handle_key((code + 8).into(), pressed, InputTime::now())
                    }),
                }
                let (Person(code, pressed) | Program(code, pressed) | App(code, pressed)) = step
                else {
                    continue;
                };
                // The box hears one press of a key that two keyboards hold.
                let first = pressed && down.insert(code);
                if !pressed {
                    down.remove(&code);
                }
                if told.contains(&i) {
                    to_reader.push((code, pressed));
                } else if first && open.is_some() {
                    to_box.push(code);
                }
            }
            h.roundtrip(&mut agent);
            assert_eq!(heard(&reports), to_reader, "{what}: the reader");
            let presses = agent.side.keys.iter().filter(|k| k.1).map(|k| k.0);
            assert_eq!(presses.collect::<Vec<_>>(), to_box, "{what}: the box");
        }
    }

    #[test]
    fn in_a_password_field_or_box_the_reader_hears_its_commands_and_no_letter() {
        for marked_window in [false, true] {
            let (mut h, _c, _grabs, reports) = reader_over("notepad");
            let mut c = h.connect_as(crate::mapfocus::TEST_NETWORK_PID);
            let t = h.map_toplevel(&mut c, "reprise.network", 400, 300);
            h.state.focus_window(t.id);
            c.text_input();
            let mut takes_password = |h: &mut Harness, on: bool| {
                if marked_window {
                    let tag = if on { reprisebus::tagmark::PASSWORD.onto("") } else { "".into() };
                    h.state.set_tag(t.id, &tag);
                } else {
                    let purpose =
                        if on { ContentPurpose::Password } else { ContentPurpose::Normal };
                    let ti = &c.side.text_inputs[0];
                    ti.enable();
                    ti.set_content_type(ContentHint::None, purpose);
                    ti.commit();
                }
                h.roundtrip(&mut c);
                std::mem::take(&mut c.side.keys)
            };
            takes_password(&mut h, true);
            let tap = |k| [(k, true), (k, false)];
            let held = |by, k| [(by, true), (k, true), (k, false), (by, false)];
            let capital = held(KEY_LEFTSHIFT, KEY_S);
            keys(&mut h, &[tap(KEY_SPACE), tap(KEY_ENTER)].concat());
            keys(&mut h, &capital);
            assert_eq!(heard(&reports), tap(KEY_ENTER), "marked window: {marked_window}");
            let chords = [KEY_INSERT, KEY_LEFTCTRL].map(|by| held(by, KEY_S)).concat();
            keys(&mut h, &chords);
            keys(&mut h, &held(KEY_LEFTCTRL, KEY_A));
            assert_eq!(heard(&reports), [&chords[..], &held(KEY_LEFTCTRL, KEY_A)].concat());
            keys(&mut h, &[(KEY_S, true)]);
            let typed = takes_password(&mut h, false);
            let taken = [&tap(KEY_SPACE)[..], &tap(KEY_ENTER), &capital, &tap(KEY_LEFTCTRL)];
            let last = [&held(KEY_LEFTCTRL, KEY_A)[..], &[(KEY_S, true)]].concat();
            assert_eq!(typed, [taken.concat(), last].concat(), "it gets what it did before");
            let mut program = h.connect();
            let vk = program.virtual_keyboard();
            program.vk_key(vk, KEY_S, false);
            h.roundtrip(&mut program);
            keys(&mut h, &[(KEY_S, false)]);
            assert_eq!(heard(&reports), [], "no release of a letter of the password");
            keys(&mut h, &tap(KEY_S));
            assert_eq!(heard(&reports), tap(KEY_S));
        }
    }

    #[test]
    fn a_window_of_a_listed_prompt_program_or_of_the_keyrings_is_a_password_prompt() {
        use crate::mapfocus::{TEST_LISTED_PROMPT_PID, TEST_PROMPTER_PID};
        let mut h = Harness::new();
        h.output("eDP-1", 1920, 1080);
        let mut kiod = h.connect_as(TEST_LISTED_PROMPT_PID);
        h.map_toplevel(&mut kiod, "org.kde.kiod6", 300, 200);
        h.roundtrip(&mut kiod);
        assert_eq!(secret_prompt(&h.state), Some(Prompt::Other), "in [focus] prompts by default");
        h.state.config.focus.prompts.clear();
        assert_eq!(secret_prompt(&h.state), None);
        let mut gcr = h.connect_as(TEST_PROMPTER_PID);
        h.map_toplevel(&mut gcr, "gcr-prompter", 300, 200);
        assert_eq!(secret_prompt(&h.state), Some(Prompt::Other), "whatever the list says");
    }

    #[test]
    fn a_reader_grabbing_the_keyboard_leaves_the_lock_bind_to_reprise() {
        let (mut h, mut c, grabs, _reports) = reader_over("notepad");
        lock(&grabs).grab_all(":1.7", true);
        keys(&mut h, &[(KEY_S, true), (KEY_S, false)]);
        h.roundtrip(&mut c);
        assert!(c.side.keys.is_empty(), "the reader takes plain keys");
        keys(&mut h, &[(KEY_LEFTMETA, true), (KEY_L, true)]);
        assert!(h.state.desktop_locked(), "Super+L locks");
    }
}
