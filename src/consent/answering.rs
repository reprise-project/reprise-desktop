//! Which prompts an app's RemoteDesktop session answers once the person let it, through the
//! portal's objects.

use super::tests::{
    arm, click, consent_prompt, open_location_prompt, prompt_and_window, tap, under_input_method,
};
use crate::harness::input_client::reprise_input_v1::{PromptKind, RepriseInputV1};
use crate::harness::input_client::reprise_keys_v1::{KeyState, RepriseKeysV1};
use crate::harness::input_client::reprise_prompt_v1::ReprisePromptV1;
use crate::harness::{Harness, TestClient, Toplevel};
use crate::inputproto::InputSource;
use crate::mapfocus::TEST_PROMPT_PID;

const DESK: &str = "org.example.Desk";
const CHAT: &str = "org.example.Chat";
const MAPS: &str = "org.example.Maps";
const LEFT: u32 = 0x110;
const KEY_ESC: u32 = 1;
const KEY_A: u32 = 30;
const KEY_B: u32 = 48;

pub(crate) struct Portal {
    pub(crate) c: TestClient,
    pub(crate) input: RepriseInputV1,
}

impl Portal {
    pub(crate) fn new(h: &mut Harness) -> Portal {
        let c = h.connect_portal();
        let input = c.bind("reprise_input_v1", 18);
        Portal { c, input }
    }

    /// `answers`: the session may answer prompts.
    pub(crate) fn session(&mut self, h: &mut Harness, app: &str, answers: bool) -> RepriseKeysV1 {
        let keys = self.input.create_app_keys(app.into(), &self.c.qh(), ());
        if answers {
            keys.answer_prompts(1);
        }
        h.roundtrip(&mut self.c);
        keys
    }

    fn describe(&mut self, h: &mut Harness, kind: PromptKind, app: &str) -> ReprisePromptV1 {
        let pid = u32::try_from(TEST_PROMPT_PID).unwrap();
        let p = (self.input).describe_prompt(pid, kind, app.into(), &self.c.qh(), ());
        h.roundtrip(&mut self.c);
        p
    }

    fn key(&mut self, h: &mut Harness, keys: &RepriseKeysV1, code: u32) {
        for state in [KeyState::Pressed, KeyState::Released] {
            keys.key(code, state);
        }
        h.roundtrip(&mut self.c);
    }

    pub(crate) fn click(&mut self, h: &mut Harness, keys: &RepriseKeysV1, at: (i32, i32)) {
        keys.pointer_motion_absolute("o".into(), f64::from(at.0), f64::from(at.1));
        h.roundtrip(&mut self.c);
        h.state.settle_pointer();
        for state in [KeyState::Pressed, KeyState::Released] {
            keys.pointer_button(LEFT, state);
        }
        h.roundtrip(&mut self.c);
    }
}

fn middle(h: &Harness, t: &Toplevel) -> (i32, i32) {
    let r = h.state.win(t.id).unwrap().frame_rect();
    (r.x + r.width / 2, r.y + r.height / 2)
}

/// Whether the session's click and key both reach the prompt; fails when only one does.
fn answers(
    h: &mut Harness,
    portal: &mut Portal,
    keys: &RepriseKeysV1,
    (p, prompt): (&mut TestClient, &Toplevel),
) -> bool {
    p.side.keys.clear();
    p.side.buttons.clear();
    let at = middle(h, prompt);
    portal.click(h, keys, at);
    portal.key(h, keys, KEY_A);
    h.roundtrip(p);
    let clicked = p.side.buttons == [(LEFT, true), (LEFT, false)];
    let typed = p.side.keys == [(KEY_A, true), (KEY_A, false)];
    assert_eq!(clicked, typed, "clicks and keys go the same way");
    assert!(clicked || p.side.buttons.is_empty() && p.side.keys.is_empty());
    clicked
}

#[test]
fn a_session_answers_another_apps_permission_prompt_while_the_person_lets_it() {
    let mut h = Harness::new();
    let ((mut p, prompt), _app) = prompt_and_window(&mut h);
    let mut portal = Portal::new(&mut h);
    let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
    let keys = portal.session(&mut h, DESK, false);
    assert!(
        !answers(&mut h, &mut portal, &keys, (&mut p, &prompt)),
        "off until the portal says so"
    );
    assert!(crate::promptnotice::is_up(&h.state), "and it says why");
    crate::promptnotice::hide(&mut h.state);
    keys.answer_prompts(1);
    assert!(answers(&mut h, &mut portal, &keys, (&mut p, &prompt)));
    assert!(!crate::promptnotice::is_up(&h.state), "nothing was refused");
    keys.answer_prompts(0);
    assert!(
        !answers(&mut h, &mut portal, &keys, (&mut p, &prompt)),
        "the running session lost it at once"
    );
}

#[test]
fn a_sessions_click_counts_right_after_its_own_moves_and_waits_after_anothers() {
    use crate::harness::clock::advance;
    use reprisekit::controls::form::CONSENT_ARM;
    const KEYPAD_6: u32 = 77;
    type Moves = fn(&mut Harness, &mut Portal, &RepriseKeysV1, &RepriseKeysV1, (f64, f64));
    let rows: [(&str, Moves, bool); 4] = [
        (
            "its own",
            |h, portal, own, _, (x, y)| {
                for i in 0..4 {
                    advance(CONSENT_ARM / 5);
                    own.pointer_motion_absolute("o".into(), x + f64::from(i), y);
                    h.roundtrip(&mut portal.c);
                }
            },
            true,
        ),
        (
            "another's",
            |h, portal, _, other, (x, y)| {
                other.pointer_motion_absolute("o".into(), x, y);
                h.roundtrip(&mut portal.c);
            },
            false,
        ),
        (
            "another's, then its own",
            |h, portal, own, other, (x, y)| {
                other.pointer_motion_absolute("o".into(), x, y);
                own.pointer_motion_absolute("o".into(), x + 1.0, y);
                h.roundtrip(&mut portal.c);
            },
            false,
        ),
        (
            "the keypad another holds",
            |h, portal, own, other, (x, y)| {
                own.pointer_motion_absolute("o".into(), x - 40.0, y);
                other.key(KEYPAD_6, KeyState::Pressed);
                h.roundtrip(&mut portal.c);
                let from = h.state.pointer_location();
                advance(CONSENT_ARM);
                h.until("the pointer glides", |s| s.pointer_location() != from);
            },
            false,
        ),
    ];
    for (what, moves, at_once) in rows {
        let mut config = crate::config::Config::default();
        config.accessibility.mouse_keys = true;
        config.accessibility.mouse_keys_num_lock = false;
        let mut h = Harness::with_config(config);
        let ((mut p, prompt), _app) = prompt_and_window(&mut h);
        h.state.mousekeys_configured();
        let mut portal = Portal::new(&mut h);
        let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
        let own = portal.session(&mut h, DESK, true);
        let other = portal.session(&mut h, MAPS, false);
        let (x, y) = middle(&h, &prompt);
        advance(CONSENT_ARM);
        moves(
            &mut h,
            &mut portal,
            &own,
            &other,
            (f64::from(x), f64::from(y)),
        );
        for want in [at_once, true] {
            p.side.buttons.clear();
            for state in [KeyState::Pressed, KeyState::Released] {
                own.pointer_button(LEFT, state);
            }
            h.roundtrip(&mut portal.c);
            h.roundtrip(&mut p);
            assert_eq!(!p.side.buttons.is_empty(), want, "{what}");
            other.key(KEYPAD_6, KeyState::Released);
            h.roundtrip(&mut portal.c);
            advance(CONSENT_ARM * 2);
        }
    }
}

#[test]
fn a_key_slow_keys_holds_answers_as_its_session_may_when_accepted() {
    for (pressed, accepted) in [(false, false), (true, true), (true, false), (false, true)] {
        let mut h = Harness::new();
        let ((mut p, _), _app) = prompt_and_window(&mut h);
        let mut portal = Portal::new(&mut h);
        let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
        let keys = portal.session(&mut h, DESK, pressed);
        let a = &mut h.state.config.accessibility;
        a.slow_keys = true;
        a.slow_keys_delay = 1;
        h.state.aids_configured();
        keys.key(KEY_A, KeyState::Pressed);
        keys.answer_prompts(accepted.into());
        h.roundtrip(&mut portal.c);
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.dispatch();
        keys.key(KEY_A, KeyState::Released);
        h.roundtrip(&mut portal.c);
        h.roundtrip(&mut p);
        let typed = p.side.keys.contains(&(KEY_A, true));
        assert_eq!(typed, accepted, "{pressed} at the press");
        assert_eq!(crate::promptnotice::is_up(&h.state), !accepted);
    }
}

#[test]
fn with_the_right_only_the_person_answers_prompts_that_are_not_another_apps_permission() {
    use PromptKind::{Control, Permission};
    let told = [
        ("another app's permission", Some((Permission, CHAT)), true),
        (
            "remote control or input capture",
            Some((Control, CHAT)),
            false,
        ),
        ("its own remote control", Some((Control, DESK)), false),
        ("its own permission", Some((Permission, DESK)), false),
        (
            "its own, in other letters",
            Some((Permission, "org.example.desk")),
            false,
        ),
        ("an app nobody knows", Some((Permission, "")), false),
        ("nothing told of it", None, false),
    ];
    for (what, told, want) in told {
        let mut h = Harness::new();
        let ((mut p, prompt), _app) = prompt_and_window(&mut h);
        let mut portal = Portal::new(&mut h);
        let _told = told.map(|(kind, app)| portal.describe(&mut h, kind, app));
        let keys = portal.session(&mut h, DESK, true);
        let got = answers(&mut h, &mut portal, &keys, (&mut p, &prompt));
        assert_eq!(got, want, "{what}");
        p.side.keys.clear();
        tap(&mut h, InputSource::Physical, KEY_A);
        h.roundtrip(&mut p);
        assert_eq!(p.side.keys.len(), 2, "{what}: the person's own key");
    }
}

#[test]
fn a_prompt_told_of_twice_or_no_more_is_the_persons_alone() {
    let mut h = Harness::new();
    let ((mut p, prompt), _app) = prompt_and_window(&mut h);
    let mut portal = Portal::new(&mut h);
    let keys = portal.session(&mut h, DESK, true);
    let first = portal.describe(&mut h, PromptKind::Permission, CHAT);
    let second = portal.describe(&mut h, PromptKind::Permission, CHAT);
    assert!(
        !answers(&mut h, &mut portal, &keys, (&mut p, &prompt)),
        "two descriptions of one process"
    );
    second.destroy();
    assert!(answers(&mut h, &mut portal, &keys, (&mut p, &prompt)));
    first.destroy();
    assert!(
        !answers(&mut h, &mut portal, &keys, (&mut p, &prompt)),
        "its description went"
    );
}

#[test]
fn a_session_of_an_unnamed_app_gets_no_right() {
    let mut h = Harness::new();
    let ((mut p, prompt), _app) = prompt_and_window(&mut h);
    let mut portal = Portal::new(&mut h);
    let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
    let keys = portal.session(&mut h, "", true);
    assert!(!answers(&mut h, &mut portal, &keys, (&mut p, &prompt)));
}

#[test]
fn each_session_is_judged_by_itself_and_one_that_starts_under_the_prompt_too() {
    let mut h = Harness::new();
    let ((mut p, prompt), _app) = prompt_and_window(&mut h);
    let mut portal = Portal::new(&mut h);
    let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
    let desk = portal.session(&mut h, DESK, true);
    let other = portal.session(&mut h, "org.example.Other", false);
    let own = portal.session(&mut h, CHAT, true);
    assert!(answers(&mut h, &mut portal, &desk, (&mut p, &prompt)));
    assert!(
        !answers(&mut h, &mut portal, &other, (&mut p, &prompt)),
        "another session's right is not its own"
    );
    assert!(
        !answers(&mut h, &mut portal, &own, (&mut p, &prompt)),
        "a session of the app that asks"
    );
}

#[test]
fn a_libei_sender_answers_and_types_text_only_with_the_right() {
    use crate::eis::Kind;
    use crate::inputproto::DEVICE_KEYBOARD;
    for allowed in [false, true] {
        let mut h = Harness::new();
        let ((mut p, _), _app) = prompt_and_window(&mut h);
        let mut portal = Portal::new(&mut h);
        let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
        let mut peer = h.ei_keyboard_as(Kind::Sender, false, DEVICE_KEYBOARD, DESK);
        h.ei_hear(&mut peer);
        let device = (peer.heard.iter())
            .find_map(|e| match e {
                reis::event::EiEvent::DeviceResumed(r) => Some(r.device.clone()),
                _ => None,
            })
            .expect("the keyboard is resumed");
        let sender = h.state.inputproto.eis.get_mut(peer.id).unwrap();
        sender.answer_prompts(allowed);
        device.device().start_emulating(0, 0);
        let text = device.interface::<reis::ei::Text>().expect("text");
        for state in [
            reis::ei::keyboard::KeyState::Press,
            reis::ei::keyboard::KeyState::Released,
        ] {
            text.keysym('\u{416}' as u32 | 0x0100_0000, state);
            device.device().frame(0, 0);
        }
        let _ = peer.context.flush();
        h.run_for(5);
        h.roundtrip(&mut p);
        assert_eq!(!p.side.keys.is_empty(), allowed, "text no key gives");
        assert_eq!(crate::promptnotice::is_up(&h.state), !allowed);
        p.side.keys.clear();
        let keyboard = device.interface::<reis::ei::Keyboard>().expect("keys");
        for state in [
            reis::ei::keyboard::KeyState::Press,
            reis::ei::keyboard::KeyState::Released,
        ] {
            keyboard.key(KEY_A, state);
            device.device().frame(0, 0);
        }
        let _ = peer.context.flush();
        h.run_for(5);
        h.roundtrip(&mut p);
        assert_eq!(!p.side.keys.is_empty(), allowed, "keys");
    }
}

#[test]
fn a_libei_sender_the_portal_connects_starts_without_the_right() {
    use std::os::fd::AsFd;
    let mut h = Harness::new();
    let mut portal = Portal::new(&mut h);
    let (ours, _theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    let qh = portal.c.qh();
    let sender = (portal.input).connect_app_sender(ours.as_fd(), 1, DESK.into(), &qh, ());
    h.roundtrip(&mut portal.c);
    let right = |h: &Harness| {
        (h.state.inputproto.eis.clients().iter())
            .map(|c| (c.app().to_string(), c.answers_prompts()))
            .collect::<Vec<_>>()
    };
    assert_eq!(right(&h), [(DESK.to_string(), false)]);
    sender.answer_prompts(1);
    h.roundtrip(&mut portal.c);
    assert_eq!(right(&h), [(DESK.to_string(), true)]);
    sender.answer_prompts(0);
    h.roundtrip(&mut portal.c);
    assert_eq!(right(&h), [(DESK.to_string(), false)]);
}

#[test]
fn a_lock_stops_the_answers_and_the_same_session_has_the_right_again_after_it() {
    let mut h = Harness::new();
    let ((mut p, prompt), _app) = prompt_and_window(&mut h);
    let mut portal = Portal::new(&mut h);
    let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
    let keys = portal.session(&mut h, DESK, true);
    crate::lockview::lock(&mut h.state);
    h.dispatch();
    assert!(!answers(&mut h, &mut portal, &keys, (&mut p, &prompt)));
    crate::lockview::unlock(&mut h.state);
    h.dispatch();
    h.roundtrip(&mut p);
    assert!(answers(&mut h, &mut portal, &keys, (&mut p, &prompt)));
}

#[test]
fn the_right_answers_the_location_prompt_of_another_app_once_it_is_armed() {
    for (app, may) in [(DESK, true), (MAPS, false)] {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        open_location_prompt(&mut h);
        let mut portal = Portal::new(&mut h);
        let keys = portal.session(&mut h, app, true);
        portal.key(&mut h, &keys, KEY_ESC);
        assert_eq!(h.state.dialogs.views.len(), 1, "{app}: before the 500 ms");
        arm(&mut h);
        portal.key(&mut h, &keys, KEY_A);
        assert_eq!(h.state.dialogs.views.len(), 1, "{app}: a bare letter");
        portal.key(&mut h, &keys, KEY_ESC);
        assert_eq!(h.state.dialogs.views.is_empty(), may, "{app}");
    }
}

#[test]
fn the_right_never_reaches_the_session_end_box() {
    let mut h = Harness::new();
    h.output("o", 800, 600);
    let fields = reprisekit::controls::endsession::Fields {
        goal: reprisekit::controls::endsession::Goal::LogOff,
        rows: Vec::new(),
        icon: None,
        critical: false,
        unchecked: false,
        closed: Default::default(),
        room: None,
    };
    let t = &h.state.config.theme;
    let (px, u) = (t.fonts.size_px, t.text);
    let d = crate::dialog::Dialog::end_session(&fields, &h.state.text, px, u);
    h.state.open_dialog(d);
    h.dispatch();
    arm(&mut h);
    let mut portal = Portal::new(&mut h);
    let keys = portal.session(&mut h, DESK, true);
    let r = h.state.dialogs.views[0].rect();
    portal.click(&mut h, &keys, (r.x + r.width / 2, r.y + r.height / 2));
    let up = crate::promptnotice::is_up(&h.state);
    assert!(up, "a click there says why it does nothing");
    portal.key(&mut h, &keys, KEY_ESC);
    assert_eq!(h.state.dialogs.views.len(), 1, "an app's Escape");
    tap(&mut h, InputSource::Physical, KEY_ESC);
    assert!(h.state.dialogs.views.is_empty(), "the person's Escape");
}

#[test]
fn the_right_picks_an_area_for_another_app() {
    for (asker, may) in [
        (Some(CHAT), true),
        (Some(DESK), false),
        (Some(""), false),
        (None, false),
    ] {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let mut portal = Portal::new(&mut h);
        let keys = portal.session(&mut h, DESK, true);
        let log = crate::harness::screenshot::Log::default();
        let pick = (portal.input).pick_area("Chat".into(), &portal.c.qh(), log);
        if let Some(app) = asker {
            pick.asker(app.into());
            // Only the first one counts.
            pick.asker(CHAT.into());
        }
        h.roundtrip(&mut portal.c);
        let v = h.state.panels.region.as_mut().expect("the overlay is open");
        v.arm();
        for (x, y, state) in [
            (100.0, 100.0, KeyState::Pressed),
            (300.0, 200.0, KeyState::Released),
        ] {
            keys.pointer_motion_absolute("o".into(), x, y);
            keys.pointer_button(LEFT, state);
            h.roundtrip(&mut portal.c);
        }
        assert_eq!(h.state.panels.region.is_none(), may, "{asker:?}");
        assert_eq!(crate::promptnotice::is_up(&h.state), !may, "{asker:?}");
    }
}

#[test]
fn the_right_does_not_outrun_the_wait_after_a_wake() {
    let mut h = Harness::new();
    let o = h.output("o", 800, 600);
    h.state.test_power.push((o, true));
    let mut p = consent_prompt(&mut h);
    let mut portal = Portal::new(&mut h);
    let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
    let keys = portal.session(&mut h, DESK, true);
    portal.key(&mut h, &keys, KEY_A);
    h.roundtrip(&mut p);
    assert_eq!(p.side.keys, [(KEY_A, true), (KEY_A, false)]);
    p.side.keys.clear();
    crate::idle::screen_off(&mut h.state);
    portal.key(&mut h, &keys, KEY_A);
    assert!(crate::wake::awaits_picture(&h.state), "the key woke it");
    portal.key(&mut h, &keys, KEY_A);
    h.roundtrip(&mut p);
    assert_eq!(p.side.keys, [], "a key before the picture is back");
    let up = crate::promptnotice::is_up(&h.state);
    assert!(!up, "it may answer, only not yet");
}

/// Keys of two sessions go into an input method's grab in one turn, `first` with the right or the
/// `second`; the input method then answers with `echo`.
fn mixed_turn(first: bool, second: bool, codes: [u32; 2], echo: u32) -> bool {
    let mut h = Harness::new();
    let (mut ime, vk) = under_input_method(&mut h);
    let mut portal = Portal::new(&mut h);
    let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
    let a = portal.session(&mut h, DESK, first);
    let b = portal.session(&mut h, "org.example.Other", second);
    portal.key(&mut h, &a, codes[0]);
    portal.key(&mut h, &b, codes[1]);
    let mut p = consent_prompt(&mut h);
    for down in [true, false] {
        ime.vk_key(vk, echo, down);
        h.roundtrip(&mut ime);
    }
    h.roundtrip(&mut p);
    !p.side.keys.is_empty()
}

#[test]
fn an_input_methods_keys_for_two_sessions_have_the_right_only_when_it_is_the_keys_own() {
    const NEW: u32 = 33;
    for (first, second) in [(true, false), (false, true)] {
        let what = format!("{first} {second}");
        let turn = |codes, echo| mixed_turn(first, second, codes, echo);
        assert_eq!(
            turn([KEY_A, KEY_B], KEY_A),
            first,
            "{what}: the first's key"
        );
        assert_eq!(turn([KEY_A, KEY_B], KEY_B), second, "{what}: the second's");
        assert!(!turn([KEY_A, KEY_A], KEY_A), "{what}: a key both pressed");
        assert!(!turn([KEY_A, KEY_B], NEW), "{what}: a key neither pressed");
    }
}

#[test]
fn an_input_methods_own_key_for_one_session_follows_that_sessions_right() {
    for may in [true, false] {
        let mut h = Harness::new();
        let (mut ime, vk) = under_input_method(&mut h);
        let mut portal = Portal::new(&mut h);
        let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
        let keys = portal.session(&mut h, DESK, may);
        portal.key(&mut h, &keys, KEY_A);
        let mut p = consent_prompt(&mut h);
        for down in [true, false] {
            ime.vk_key(vk, KEY_B, down);
            h.roundtrip(&mut ime);
        }
        h.roundtrip(&mut p);
        assert_eq!(!p.side.keys.is_empty(), may, "right {may}");
    }
}

#[test]
fn a_session_that_ended_leaves_no_right_to_its_input_methods_keys() {
    let mut h = Harness::new();
    let (mut ime, vk) = under_input_method(&mut h);
    let mut portal = Portal::new(&mut h);
    let _told = portal.describe(&mut h, PromptKind::Permission, CHAT);
    let keys = portal.session(&mut h, DESK, true);
    portal.key(&mut h, &keys, KEY_A);
    keys.destroy();
    h.roundtrip(&mut portal.c);
    let mut p = consent_prompt(&mut h);
    for down in [true, false] {
        ime.vk_key(vk, KEY_A, down);
        h.roundtrip(&mut ime);
    }
    h.roundtrip(&mut p);
    assert_eq!(p.side.keys, []);
}

#[test]
fn the_persons_input_needs_no_right() {
    let mut h = Harness::new();
    let ((mut p, prompt), _app) = prompt_and_window(&mut h);
    click(&mut h, InputSource::Physical, &prompt);
    h.roundtrip(&mut p);
    assert_eq!(p.side.buttons, [(LEFT, true), (LEFT, false)]);
}
