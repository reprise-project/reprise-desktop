use super::BLINK;
use crate::harness::keys::*;
use crate::harness::{Harness, KeyHeard, LEFT, TestClient};
use crate::popups::Popup;

fn keys(h: &mut Harness, codes: &[(u32, bool)]) {
    for &(code, pressed) in codes {
        h.key(code, pressed);
    }
}

/// The client reads what the loop's turns sent it.
fn settle(h: &mut Harness, c: &mut TestClient) {
    h.dispatch();
    h.roundtrip(c);
}

fn last_mods(c: &TestClient) -> Option<u32> {
    (c.side.key_log.iter().rev()).find_map(|k| match *k {
        KeyHeard::Mods(m) => Some(m),
        KeyHeard::Key(..) => None,
    })
}

fn seat_focus(
    h: &Harness,
) -> Option<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface> {
    h.state.keyboard().current_focus()
}

#[test]
fn the_switcher_takes_the_keyboard_from_the_window_and_gives_it_back_with_alt_up() {
    let (mut h, mut c, _) = Harness::new().screen_and_window("test.a", 300, 200);
    let b = h.map_toplevel(&mut c, "test.b", 300, 200);
    let window = c.side.shells[b.shell].surface.clone();
    settle(&mut h, &mut c);
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
    let held = seat_focus(&h);

    keys(&mut h, &[(KEY_LEFTALT, true), (KEY_TAB, true), (KEY_TAB, false)]);
    settle(&mut h, &mut c);
    assert!(h.state.switcher.is_open());
    assert_eq!(c.side.keyboard_focus, None);
    assert_eq!(seat_focus(&h), held);
    c.side.key_log.clear();
    keys(&mut h, &[(KEY_A, true), (KEY_A, false)]);
    settle(&mut h, &mut c);
    assert_eq!(c.side.key_log, []);

    let enters = c.side.enters;
    keys(&mut h, &[(KEY_ESC, true), (KEY_ESC, false), (KEY_LEFTALT, false)]);
    settle(&mut h, &mut c);
    assert!(!h.state.switcher.is_open());
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
    assert_eq!(c.side.enters, enters + 1, "one enter when the switcher closes");
    assert!(c.side.enter_keys.is_empty());
    assert_eq!(last_mods(&c), Some(0), "Alt is up once it is released");

    c.side.key_log.clear();
    keys(&mut h, &[(KEY_A, true), (KEY_A, false)]);
    settle(&mut h, &mut c);
    assert_eq!(c.keys_heard(), [(KEY_A, true), (KEY_A, false)]);
}

#[test]
fn a_window_of_another_client_picked_in_the_switcher_alone_hears_an_enter() {
    let (mut h, mut ca, a) = Harness::new().screen_and_window("test.a", 300, 200);
    let (mut cb, b) = h.client("test.b", 300, 200);
    let picked = ca.side.shells[a.shell].surface.clone();
    settle(&mut h, &mut ca);
    settle(&mut h, &mut cb);
    let a_heard = (ca.side.enters, ca.side.leaves);
    let b_leaves = cb.side.leaves;
    keys(&mut h, &[(KEY_LEFTALT, true), (KEY_TAB, true), (KEY_TAB, false)]);
    settle(&mut h, &mut cb);
    assert_eq!(cb.side.leaves, b_leaves + 1, "the focused window hears a leave");

    h.key(KEY_LEFTALT, false);
    settle(&mut h, &mut ca);
    settle(&mut h, &mut cb);
    assert_eq!(h.state.focused, Some(a.id));
    assert_eq!(ca.side.keyboard_focus.as_ref(), Some(&picked));
    assert_eq!((ca.side.enters, ca.side.leaves), (a_heard.0 + 1, a_heard.1));
    assert_eq!(cb.side.leaves, b_leaves + 1, "the window left behind hears no second leave");
    assert_eq!(last_mods(&ca), Some(0), "Alt is up");

    h.state.focus_window(b.id);
    settle(&mut h, &mut cb);
    assert_eq!(cb.side.enters, 2);
    assert!(cb.side.enter_keys.is_empty(), "nor is it among the keys of a later enter");
}

#[test]
fn a_click_beside_the_switcher_hides_alts_release_from_its_window_alone() {
    for moves_on in [false, true] {
        let (mut h, mut ca, a) = Harness::new().screen_and_window("test.a", 300, 200);
        let (mut cb, _) = h.client("test.b", 300, 200);
        keys(&mut h, &[(KEY_LEFTALT, true), (KEY_TAB, true), (KEY_TAB, false)]);
        settle(&mut h, &mut cb);
        h.pointer_to(5.0, 700.0);
        h.button(LEFT, true);
        h.button(LEFT, false);
        settle(&mut h, &mut cb);
        assert!(!h.state.switcher.is_open());
        if moves_on {
            h.state.focus_window(a.id);
        }
        let c = if moves_on { &mut ca } else { &mut cb };
        settle(&mut h, c);
        c.side.key_log.clear();
        h.key(KEY_LEFTALT, false);
        settle(&mut h, c);
        let released = moves_on.then_some(KeyHeard::Key(KEY_LEFTALT, false));
        let heard: Vec<_> = released.into_iter().chain([KeyHeard::Mods(0)]).collect();
        assert_eq!(c.side.key_log, heard, "moves on: {moves_on}");
    }
}

#[test]
fn an_x11_window_back_from_the_switcher_learns_that_alt_is_up_and_hears_no_tap() {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::EventMask;
    const X_ALT: u8 = KEY_LEFTALT as u8 + 8;
    let back = [(KEY_LEFTSHIFT, true), (KEY_TAB, true), (KEY_TAB, false), (KEY_LEFTSHIFT, false)];
    for (name, ends, closed) in [
        ("Escape", &[(KEY_ESC, true), (KEY_ESC, false)][..], true),
        ("Shift+Tab", &back[..], false),
    ] {
        let (mut h, _c, _) = Harness::new().screen_and_window("test.a", 300, 200);
        let x = h.connect_x11();
        let mask = EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::FOCUS_CHANGE
            | EventMask::KEYMAP_STATE;
        let w = h.focus_x11(&x, mask);

        keys(&mut h, &[(KEY_LEFTALT, true), (KEY_TAB, true), (KEY_TAB, false)]);
        let mut heard = Vec::new();
        let mut hear = |h: &mut Harness, last: &str| {
            let end = std::time::Instant::now() + crate::harness::CEILING;
            while heard.last().is_none_or(|e| e != last) && std::time::Instant::now() < end {
                h.run_for(5);
                while let Some(e) = x.conn().poll_for_event().unwrap() {
                    heard.push(match e {
                        Event::KeyPress(k) => format!("press {}", k.detail),
                        Event::KeyRelease(k) => format!("release {}", k.detail),
                        Event::FocusOut(_) => "focus out".into(),
                        Event::FocusIn(_) => "focus in".into(),
                        // One bit for each key code, from 8 on.
                        Event::KeymapNotify(k) => format!("down {:?}", k.keys.iter().max()),
                        // Every client hears of a changed key map.
                        Event::MappingNotify(_) => continue,
                        e => panic!("{name}: {e:?}"),
                    });
                }
            }
            heard.clone()
        };
        let press = format!("press {X_ALT}");
        assert_eq!(hear(&mut h, &press), [press.as_str()], "{name}");
        keys(&mut h, ends);
        h.dispatch();
        assert_eq!(h.state.switcher.is_open(), !closed, "{name}");
        assert!(h.state.caret.x11_left.is_some(), "{name}: not before Alt is up");
        h.key(KEY_LEFTALT, false);
        let none = "down Some(0)";
        assert_eq!(hear(&mut h, none), [&press, "focus out", "focus in", none], "{name}");
        assert_eq!(h.state.focused, Some(w), "{name}");
    }
}

#[test]
fn a_keyboard_bound_under_the_switcher_hears_one_enter_when_it_closes() {
    let (mut h, mut c, _) = Harness::new().screen_and_window("test.a", 300, 200);
    h.map_toplevel(&mut c, "test.b", 300, 200);
    settle(&mut h, &mut c);
    keys(&mut h, &[(KEY_LEFTALT, true), (KEY_TAB, true), (KEY_TAB, false)]);
    settle(&mut h, &mut c);
    let enters = c.side.enters;

    let _second = c.seat().get_keyboard(&c.queue.handle(), ());
    settle(&mut h, &mut c);
    assert_eq!(c.side.enters, enters, "no enter while the switcher is up");
    keys(&mut h, &[(KEY_ESC, true), (KEY_ESC, false), (KEY_LEFTALT, false)]);
    settle(&mut h, &mut c);
    assert_eq!(c.side.enters, enters + 2, "one enter for each keyboard");
}

#[test]
fn an_emoji_picked_over_a_window_reaches_it() {
    let (mut h, mut c, _) = Harness::new().screen_and_window("test.app", 300, 200);
    settle(&mut h, &mut c);
    h.state.toggle_emoji();
    settle(&mut h, &mut c);
    assert_eq!(c.side.keyboard_focus, None, "the window hears a leave");

    c.side.key_log.clear();
    keys(&mut h, &[(KEY_ENTER, true), (KEY_ENTER, false)]);
    settle(&mut h, &mut c);
    assert!(c.side.keyboard_focus.is_some(), "the window has the keyboard back");
    assert_eq!(c.keys_heard(), [(KEY_Q, true), (KEY_Q, false)]);
}

/// The client turns its field on or off.
fn field(h: &mut Harness, c: &mut TestClient, on: bool) {
    let ti = &c.side.text_inputs[0];
    if on {
        ti.enable()
    } else {
        ti.disable()
    }
    ti.commit();
    settle(h, c);
}

fn open_emoji(h: &mut Harness, c: &mut TestClient) {
    h.state.toggle_emoji();
    h.until("the picker", |s| s.panels.emojiview.is_some());
    settle(h, c);
    field(h, c, false);
}

#[test]
fn an_emoji_picked_over_a_field_waits_until_that_is_on_again() {
    type Way<'a> = (&'a str, fn(&mut Harness, &mut TestClient), usize, &'a [(u32, bool)]);
    let typed = [(KEY_Q, true), (KEY_Q, false), (KEY_A, true), (KEY_A, false)];
    let second_pick = |h: &mut Harness, c: &mut TestClient| {
        open_emoji(h, c);
        h.tap_key(KEY_ENTER)
    };
    let click = |h: &mut Harness, _: &mut TestClient| {
        let (x, y) = h.centre(h.state.focused.unwrap());
        h.click(x, y)
    };
    let ways: [Way; 5] = [
        ("nothing", |_, _| {}, 1, &[]),
        ("a second pick", second_pick, 2, &[]),
        ("a key", |h, _| h.tap_key(KEY_A), 0, &typed),
        ("a click", click, 0, &typed[..2]),
        ("another window", |h, c| _ = h.map_toplevel(c, "test.b", 300, 200), 0, &[]),
    ];
    for (what, between, picks, heard) in ways {
        let (mut h, mut c, _) = Harness::new().screen_and_window("test.a", 300, 200);
        c.text_input();
        settle(&mut h, &mut c);
        field(&mut h, &mut c, true);
        open_emoji(&mut h, &mut c);
        // A tap on an on-screen keyboard.
        h.state.pressed_into(Some(&c.server), Default::default());
        h.tap_key(KEY_ENTER);
        c.side.key_log.clear();
        between(&mut h, &mut c);
        settle(&mut h, &mut c);
        assert_eq!(c.side.text_commits, [""; 0], "{what}: before");
        field(&mut h, &mut c, true);
        let texts = vec!["😀".repeat(picks); picks.min(1)];
        assert_eq!((&c.side.text_commits, c.keys_heard()), (&texts, heard.to_vec()), "{what}");
    }
}

const PASTE: [(u32, bool); 4] =
    [(KEY_LEFTCTRL, true), (KEY_V, true), (KEY_V, false), (KEY_LEFTCTRL, false)];

#[test]
fn a_clipboard_history_pick_reaches_the_window_once_after_its_programs_pong() {
    type Way<'a> = (&'a str, fn(&mut Harness), &'a [(u32, bool)]);
    let typed = [&PASTE[..], &[(KEY_A, true), (KEY_A, false)]].concat();
    let click = |h: &mut Harness| {
        let (x, y) = h.centre(h.state.focused.unwrap());
        h.click(x, y)
    };
    let lock = |h: &mut Harness| {
        crate::lockview::lock(&mut h.state);
        h.dispatch();
        crate::lockview::unlock(&mut h.state);
    };
    let ways: [Way; 7] = [
        ("nothing", |_| {}, &PASTE),
        ("a key", |h| h.tap_key(KEY_A), &typed),
        ("a click", click, &PASTE),
        (
            "a second pick",
            |h| {
                h.open_history();
                h.tap_key(KEY_ENTER)
            },
            &PASTE,
        ),
        ("a hang", |h| h.state.ping_runs_out(h.state.focused.unwrap()), &PASTE),
        ("another window", |h| h.state.focus_window(h.state.windows[0].id), &[]),
        ("the lock", lock, &[]),
    ];
    for (what, between, heard) in ways {
        let (mut h, mut c, _) = Harness::new().screen_and_window("test.a", 300, 200);
        let mut b = h.connect();
        h.map_toplevel(&mut b, "test.b", 300, 200);
        settle(&mut h, &mut b);
        h.open_history();
        settle(&mut h, &mut b);
        assert_eq!(b.side.keyboard_focus, None, "{what}: the window hears a leave");
        b.side.key_log.clear();
        h.tap_key(KEY_ENTER);
        h.dispatch();
        // Another program's.
        h.state.ping(h.state.windows[0].id);
        settle(&mut h, &mut c);
        b.hear();
        assert!(b.side.keyboard_focus.is_some(), "{what}: it has the keyboard back");
        assert_eq!(b.keys_heard(), [], "{what}: before its pong");
        between(&mut h);
        settle(&mut h, &mut b);
        settle(&mut h, &mut c);
        assert_eq!(b.keys_heard(), heard, "{what}");
        assert_eq!(c.keys_heard(), [], "{what}: the other window");
    }
}

#[test]
fn a_paste_lets_go_of_a_ctrl_only_for_a_person_who_does_not_hold_it() {
    for (held, heard) in [(false, 4), (true, 3)] {
        let (mut h, mut c, _) = Harness::new().screen_and_window("test.a", 300, 200);
        if held {
            h.key(KEY_LEFTCTRL, true);
        }
        h.open_history();
        if !held {
            // The panel has the keys, so the window never hears of this one.
            h.key(KEY_LEFTCTRL, true);
        }
        settle(&mut h, &mut c);
        c.side.key_log.clear();
        h.state.close_picker::<reprisekit::controls::cliphistory::ClipHistory>();
        h.state.send_paste();
        settle(&mut h, &mut c);
        assert_eq!(c.keys_heard(), PASTE[..heard], "held before: {held}");
        h.key(KEY_LEFTCTRL, false);
        settle(&mut h, &mut c);
        assert_eq!(c.keys_heard(), PASTE, "held before: {held}, after its release");
    }
}

#[test]
fn remote_keys_under_a_local_capture_reach_the_window_without_a_leave() {
    let (mut h, mut c, _) = Harness::new().screen_and_window("test.app", 300, 200);
    settle(&mut h, &mut c);
    let capture = h.state.inputproto.capture.next_id();
    h.state.inputproto.capture.active =
        Some(crate::inputcapture::Active { capture, activation_id: 1 });
    let heard = (c.side.enters, c.side.leaves);
    c.side.key_log.clear();
    for _ in 0..2 {
        h.remote_key(KEY_A, true);
        h.remote_key(KEY_A, false);
    }
    settle(&mut h, &mut c);
    assert_eq!(c.keys_heard(), [(KEY_A, true), (KEY_A, false), (KEY_A, true), (KEY_A, false)]);
    assert_eq!((c.side.enters, c.side.leaves), heard, "the window keeps the keyboard");
}

#[test]
fn a_client_menu_holding_the_keyboard_hears_a_leave_under_start_and_its_window_types_after() {
    let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
    let menu = h.map_popup(&mut c, t, 100, 80);
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&menu.surface));

    keys(&mut h, &[(KEY_LEFTMETA, true), (KEY_LEFTMETA, false)]);
    settle(&mut h, &mut c);
    assert!(h.state.key_modes().up(Popup::Menu), "Start is open");
    assert_eq!(c.side.keyboard_focus, None);
    assert!(!crate::popupgrab::open(&h.state));

    keys(&mut h, &[(KEY_ESC, true), (KEY_ESC, false)]);
    settle(&mut h, &mut c);
    assert!(c.side.keyboard_focus.is_some());
    c.side.key_log.clear();
    keys(&mut h, &[(KEY_A, true), (KEY_A, false)]);
    settle(&mut h, &mut c);
    assert_eq!(c.keys_heard(), [(KEY_A, true), (KEY_A, false)]);
}

#[test]
fn a_popup_that_takes_every_key_withholds_the_window_and_escape_gives_one_enter() {
    type Open = fn(&mut Harness, crate::window::WindowId);
    let openers: [(&str, &str, Open); 6] = [
        ("Classic Start", "classic", |h, _| h.state.toggle_start_from_keys()),
        ("Glass Start", "glass", |h, _| h.state.toggle_start_from_keys()),
        ("a window menu", "classic", |h, w| h.state.open_window_menu_below(w)),
        ("the launcher", "classic", |h, _| h.state.toggle_launcher()),
        ("the overview", "classic", |h, _| h.state.open_overview()),
        ("the calendar", "classic", |h, _| {
            let bar = h.state.bars[0].tree;
            crate::calendarview::clock_press(&mut h.state, bar, (0, 0), 0, false);
        }),
    ];
    for (name, style, open) in openers {
        let toml = format!("startmenu_style = \"{style}\"\n");
        let (mut h, mut c, t) = Harness::with_toml(&toml).screen_and_window("test.app", 300, 200);
        let window = c.side.shells[t.shell].surface.clone();
        settle(&mut h, &mut c);
        let (held, enters, leaves) = (seat_focus(&h), c.side.enters, c.side.leaves);

        open(&mut h, t.id);
        settle(&mut h, &mut c);
        let keyboard = h.state.keyboard();
        assert!(keyboard.is_withheld(), "{name}: withheld");
        assert_eq!(seat_focus(&h), held, "{name}: the seat's focus stays");
        assert_eq!(h.state.focused, Some(t.id), "{name}");
        assert_eq!(
            c.side.shells[t.shell].activated.last(),
            Some(&true),
            "{name}: the toplevel stays activated"
        );
        assert_eq!(c.side.keyboard_focus, None, "{name}");
        assert_eq!(c.side.leaves, leaves + 1, "{name}: one leave");
        c.side.key_log.clear();
        keys(&mut h, &[(KEY_A, true), (KEY_A, false)]);
        settle(&mut h, &mut c);
        assert_eq!(c.keys_heard(), [], "{name}: the window hears no key");

        // A search field takes the first Escape to clear what was typed.
        for _ in 0..2 {
            keys(&mut h, &[(KEY_ESC, true), (KEY_ESC, false)]);
            settle(&mut h, &mut c);
        }
        assert!(!keyboard.is_withheld(), "{name}: Escape closes it");
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window), "{name}");
        assert_eq!(c.side.enters, enters + 1, "{name}: one enter");
        c.side.key_log.clear();
        keys(&mut h, &[(KEY_A, true), (KEY_A, false)]);
        settle(&mut h, &mut c);
        assert_eq!(c.keys_heard(), [(KEY_A, true), (KEY_A, false)], "{name}: typing reaches it");
    }
}

#[test]
fn start_from_the_keys_closes_x11_menus() {
    use crate::xwayland::menus::DISMISSES;
    let (mut h, mut c, _) = Harness::new().screen_and_window("test.app", 300, 200);
    settle(&mut h, &mut c);

    DISMISSES.set(0);
    keys(&mut h, &[(KEY_LEFTMETA, true), (KEY_LEFTMETA, false)]);
    settle(&mut h, &mut c);
    assert!(h.state.key_modes().up(Popup::Menu), "Start is open");
    assert_eq!(DISMISSES.get(), 1);
}

#[test]
fn escape_from_start_over_a_bars_closed_menu_gives_the_window_the_keyboard() {
    let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
    let window = c.side.shells[t.shell].surface.clone();
    let mut bar = h.connect();
    let panel = h.map_panel(&mut bar);
    h.click(20.0, 10.0);
    h.roundtrip(&mut bar);
    h.panel_popup(&mut bar, &panel, 120, 90, true);
    settle(&mut h, &mut c);
    assert!(crate::popupgrab::open(&h.state), "the bar's menu holds the grab");
    assert_eq!(h.state.focused, Some(t.id));

    keys(&mut h, &[(KEY_LEFTMETA, true), (KEY_LEFTMETA, false)]);
    settle(&mut h, &mut c);
    assert!(h.state.key_modes().up(Popup::Menu), "Start is open");
    assert!(!crate::popupgrab::open(&h.state));
    keys(&mut h, &[(KEY_ESC, true), (KEY_ESC, false)]);
    settle(&mut h, &mut c);
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
    c.side.key_log.clear();
    keys(&mut h, &[(KEY_A, true), (KEY_A, false)]);
    settle(&mut h, &mut c);
    assert_eq!(c.keys_heard(), [(KEY_A, true), (KEY_A, false)]);
}

fn caption(h: &Harness, w: crate::window::WindowId) -> Vec<u32> {
    let frame = h.state.win(w).unwrap().frame[0];
    h.state.scene.buffer_canvas(frame).unwrap()
}

#[test]
fn the_caption_draws_inactive_while_start_holds_the_keys() {
    for look in ["classic", "blue", "glass"] {
        let toml = format!("[appearance]\ninterface = \"{look}\"\n");
        let (mut h, mut c, t) = Harness::with_toml(&toml).screen_and_window("test.app", 300, 200);
        settle(&mut h, &mut c);
        let active = caption(&h, t.id);

        h.state.toggle_start_from_keys();
        settle(&mut h, &mut c);
        assert!(!h.state.draws_active(t.id), "{look}: inactive");
        assert_ne!(caption(&h, t.id), active, "{look}: redrawn inactive");
        assert_eq!(h.state.focused, Some(t.id), "{look}: still focused");

        // The Glass Start panel's search takes the first Escape; elsewhere the second reaches
        // the window.
        for _ in 0..2 {
            keys(&mut h, &[(KEY_ESC, true), (KEY_ESC, false)]);
            settle(&mut h, &mut c);
        }
        assert!(h.state.draws_active(t.id), "{look}: active again");
        assert_eq!(caption(&h, t.id), active, "{look}: redrawn active");
    }
}

#[test]
fn a_windows_own_window_menu_leaves_its_caption_active() {
    for look in ["classic", "blue", "glass"] {
        for from_taskbar in [false, true] {
            let toml = format!("[appearance]\ninterface = \"{look}\"\n");
            let (mut h, mut c, t) =
                Harness::with_toml(&toml).screen_and_window("test.app", 300, 200);
            settle(&mut h, &mut c);
            let active = caption(&h, t.id);

            h.state.open_window_menu(t.id, (100, 100), from_taskbar);
            settle(&mut h, &mut c);
            let at = format!("{look}, from the taskbar {from_taskbar}");
            assert!(h.state.key_modes().up(Popup::Menu), "{at}: the window menu is open");
            assert!(h.state.draws_active(t.id), "{at}: active under its window menu");
            assert_eq!(caption(&h, t.id), active, "{at}: drawn active under its window menu");

            keys(&mut h, &[(KEY_ESC, true), (KEY_ESC, false)]);
            settle(&mut h, &mut c);
            assert!(!h.state.key_modes().up(Popup::Menu), "{at}: the window menu closed");
            assert!(h.state.draws_active(t.id), "{at}: active after the menu closed");
            assert_eq!(caption(&h, t.id), active, "{at}: drawn active after the menu closed");

            // Roll Up, then Roll Down.
            for (pick, rolled) in [(22, true), (17, false)] {
                h.state.open_window_menu(t.id, (100, 100), from_taskbar);
                settle(&mut h, &mut c);
                keys(&mut h, &[(pick, true), (pick, false)]);
                settle(&mut h, &mut c);
                assert_eq!(h.state.win(t.id).unwrap().shaded, rolled, "{at}");
            }
            assert_eq!(caption(&h, t.id), active, "{at}: drawn active after a row redrew it");
        }
    }
}

#[test]
fn a_keyboard_move_or_size_leaves_its_windows_caption_active() {
    for look in ["classic", "blue", "glass"] {
        for size in [false, true] {
            let toml = format!("[appearance]\ninterface = \"{look}\"\n");
            let (mut h, mut c, t) =
                Harness::with_toml(&toml).screen_and_window("test.app", 300, 200);
            settle(&mut h, &mut c);
            let active = caption(&h, t.id);

            h.state.open_window_menu_below(t.id);
            settle(&mut h, &mut c);
            // The menu's M or S: the key that picks the row leaves the keys withheld.
            let pick = if size { 31 } else { 50 };
            keys(&mut h, &[(pick, true), (pick, false)]);
            settle(&mut h, &mut c);
            let at = format!("{look}, size {size}");
            assert!(h.state.interaction.is_keyboard(), "{at}: under way");
            assert_eq!(c.side.keyboard_focus, None, "{at}: the window hears no keys");
            assert!(h.state.draws_active(t.id), "{at}: active meanwhile");
            assert_eq!(caption(&h, t.id), active, "{at}: drawn active meanwhile");

            keys(&mut h, &[(KEY_ESC, true), (KEY_ESC, false)]);
            settle(&mut h, &mut c);
            assert_eq!(h.state.interaction, crate::input::Interaction::Idle);
            assert!(h.state.draws_active(t.id), "{at}: active after");
            assert_eq!(caption(&h, t.id), active, "{at}: drawn active after");
        }
    }
}

#[test]
fn a_keyboard_move_or_size_ending_over_a_caption_button_draws_the_caption_active() {
    use reprisekit::frame::CaptionButton;
    for look in ["blue", "glass"] {
        for (size, end) in [
            (false, Some(KEY_ESC)),
            (false, Some(KEY_ENTER)),
            (false, None),
            (true, Some(KEY_ESC)),
            (true, Some(KEY_ENTER)),
            (true, None),
        ] {
            let toml =
                format!("[appearance]\ninterface = \"{look}\"\n[effects]\nhover_fade = false\n");
            let (mut h, mut c, t) =
                Harness::with_toml(&toml).screen_and_window("test.app", 300, 200);
            let close = h.close_button(t.id);
            h.pointer_to(close.0, close.1);
            settle(&mut h, &mut c);
            let active = caption(&h, t.id);
            h.pointer_to(1000.0, 600.0);

            h.state.open_window_menu_below(t.id);
            settle(&mut h, &mut c);
            let pick = if size { 31 } else { 50 };
            keys(&mut h, &[(pick, true), (pick, false)]);
            settle(&mut h, &mut c);
            let at = format!("{look}, size {size}, key {end:?}, else a click");
            assert!(h.state.interaction.is_keyboard(), "{at}: under way");
            assert_eq!(h.state.win(t.id).unwrap().hot, None, "{at}: no button lit");
            (h.state.pointer()).set_location(close.into());

            match end {
                Some(key) => keys(&mut h, &[(key, true), (key, false)]),
                None => {
                    h.button(crate::harness::LEFT, true);
                    h.button(crate::harness::LEFT, false);
                }
            }
            settle(&mut h, &mut c);
            assert_eq!(h.state.interaction, crate::input::Interaction::Idle);
            let hot = h.state.win(t.id).unwrap().hot;
            assert_eq!(hot, Some(CaptionButton::Close), "{at}: the button lights");
            assert!(caption(&h, t.id) == active, "{at}: drawn active");
        }
    }
}

#[test]
fn a_window_closing_in_its_keyboard_move_or_size_leaves_the_next_caption_active() {
    for look in ["classic", "blue", "glass"] {
        for size in [false, true] {
            let toml = format!("[appearance]\ninterface = \"{look}\"\n");
            let (mut h, mut c, next) =
                Harness::with_toml(&toml).screen_and_window("test.next", 300, 200);
            settle(&mut h, &mut c);
            let active = caption(&h, next.id);
            let moved = h.map_toplevel(&mut c, "test.moved", 300, 200);
            settle(&mut h, &mut c);
            assert!(caption(&h, next.id) != active, "{look}: inactive under it");

            h.state.open_window_menu_below(moved.id);
            settle(&mut h, &mut c);
            let pick = if size { 31 } else { 50 };
            keys(&mut h, &[(pick, true), (pick, false)]);
            settle(&mut h, &mut c);
            let at = format!("{look}, size {size}");
            assert!(h.state.interaction.is_keyboard(), "{at}: under way");

            c.destroy(moved);
            settle(&mut h, &mut c);
            assert_eq!(h.state.focused, Some(next.id), "{at}: the next has focus");
            assert!(h.state.draws_active(next.id), "{at}: active");
            assert!(caption(&h, next.id) == active, "{at}: drawn active");
        }
    }
}

#[test]
fn another_windows_window_menu_leaves_the_focused_caption_inactive() {
    let (mut h, mut c, back) = Harness::new().screen_and_window("back.app", 300, 200);
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    settle(&mut h, &mut c);
    assert_eq!(h.state.focused, Some(t.id));
    let active = caption(&h, t.id);

    h.state.open_window_menu(back.id, (100, 100), true);
    settle(&mut h, &mut c);
    assert!(!h.state.draws_active(t.id), "inactive under another window's menu");
    assert_ne!(caption(&h, t.id), active, "redrawn inactive");
}

#[test]
fn a_windows_own_menu_and_an_input_methods_grab_leave_its_caption_active() {
    let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
    settle(&mut h, &mut c);
    let active = caption(&h, t.id);

    let mut ime = h.grabbing_input_method();
    settle(&mut h, &mut ime);
    assert!(h.state.draws_active(t.id), "under the input method's grab");

    let menu = h.map_popup(&mut c, t, 120, 80);
    settle(&mut h, &mut c);
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&menu.surface));
    assert!(h.state.draws_active(t.id), "under its own menu");
    assert_eq!(caption(&h, t.id), active);
}

#[test]
fn the_caption_draws_inactive_while_a_layer_surface_holds_the_keys() {
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
    let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
    settle(&mut h, &mut c);
    let active = caption(&h, t.id);

    let mut flyout = h.connect();
    let (s, layer) = h.map_exclusive_layer_on(&mut flyout, None, Layer::Top);
    settle(&mut h, &mut c);
    assert_eq!(c.side.keyboard_focus, None);
    assert_eq!(h.state.focused, Some(t.id));
    assert!(!h.state.draws_active(t.id));
    assert_ne!(caption(&h, t.id), active, "redrawn inactive");

    layer.destroy();
    s.destroy();
    h.roundtrip(&mut flyout);
    settle(&mut h, &mut c);
    assert!(c.side.keyboard_focus.is_some());
    assert!(h.state.draws_active(t.id));
    assert_eq!(caption(&h, t.id), active);
}

#[test]
fn a_window_focused_under_a_menu_draws_active_once_the_menu_gives_the_keys_back() {
    let (mut h, mut c, a) = Harness::new().screen_and_window("test.a", 300, 200);
    settle(&mut h, &mut c);
    let a_active = caption(&h, a.id);
    let b = h.map_toplevel(&mut c, "test.b", 300, 200);
    settle(&mut h, &mut c);

    h.state.open_window_menu_below(b.id);
    settle(&mut h, &mut c);
    h.state.focus_window(a.id);
    settle(&mut h, &mut c);
    assert_eq!(h.state.focused, Some(a.id));
    assert!(!h.state.draws_active(a.id));
    assert_ne!(caption(&h, a.id), a_active);

    h.state.close_menu();
    settle(&mut h, &mut c);
    assert!(h.state.draws_active(a.id));
    assert_eq!(caption(&h, a.id), a_active);
}

#[test]
fn an_area_shot_of_the_focused_window_takes_its_caption_active() {
    // The still is taken inside the release, before any idle runs.
    use crate::input::BTN_LEFT;
    let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
    settle(&mut h, &mut c);
    let active = caption(&h, t.id);
    let f = h.state.win(t.id).unwrap().frame_rect();

    h.state.open_region(false);
    settle(&mut h, &mut c);
    assert!(!h.state.draws_active(t.id), "inactive under the overlay");
    h.pointer_to(f64::from(f.x + f.width / 2), f64::from(f.y + f.height / 2));
    h.state.region_button(BTN_LEFT, true);
    h.state.region_button(BTN_LEFT, false);
    assert!(
        matches!(h.state.shots.taken[..], [crate::screenshot::Take::Picked(_)]),
        "{:?}",
        h.state.shots.taken
    );
    assert!(h.state.draws_active(t.id), "active as the still is taken");
    assert_eq!(caption(&h, t.id), active);
}

#[test]
fn the_caret_of_a_field_rests_lit_until_the_next_key() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.toggle_launcher();
    let blinking = |h: &Harness| h.state.caret.timer.is_some();
    let turn = BLINK.as_millis() as u64;
    h.run_for(turn + turn / 2);
    assert!(blinking(&h));
    assert!(!h.state.caret.on);

    h.run_for(u64::from(reprisekit::anim::CARET_BLINKS) * turn);
    assert!(!blinking(&h), "no timer wakes the desktop");
    assert!(h.state.caret.on);

    keys(&mut h, &[(KEY_A, true), (KEY_A, false)]);
    assert!(blinking(&h));
    h.run_for(turn + turn / 2);
    assert!(!h.state.caret.on, "it blinks again");
}
