use super::BLINK;
use crate::harness::{Harness, KeyHeard, TestClient};

const ESC: u32 = 1;
const TAB: u32 = 15;
const ENTER: u32 = 28;
const A: u32 = 30;
const ALT: u32 = 56;
const SUPER: u32 = 125;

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

fn keys_heard(c: &TestClient) -> Vec<(u32, bool)> {
    (c.side.key_log.iter())
        .filter_map(|k| match *k {
            KeyHeard::Key(code, down) => Some((code, down)),
            KeyHeard::Mods(_) => None,
        })
        .collect()
}

fn seat_focus(
    h: &Harness,
) -> Option<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface> {
    h.state.seat.get_keyboard().unwrap().current_focus()
}

#[test]
fn the_switcher_takes_the_keyboard_from_the_window_and_gives_it_back_with_alt_up() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "test.a", 300, 200);
    let b = h.map_toplevel(&mut c, "test.b", 300, 200);
    let window = c.side.shells[b.shell].surface.clone();
    settle(&mut h, &mut c);
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
    let held = seat_focus(&h);

    keys(&mut h, &[(ALT, true), (TAB, true), (TAB, false)]);
    settle(&mut h, &mut c);
    assert!(h.state.switcher.is_open());
    assert_eq!(c.side.keyboard_focus, None, "the window hears a leave");
    assert_eq!(seat_focus(&h), held, "the seat's focus stays on the window");
    c.side.key_log.clear();
    keys(&mut h, &[(A, true), (A, false)]);
    settle(&mut h, &mut c);
    assert_eq!(c.side.key_log, [], "no key or modifier reaches the window");

    let enters = c.side.enters;
    keys(&mut h, &[(ESC, true), (ESC, false), (ALT, false)]);
    settle(&mut h, &mut c);
    assert!(!h.state.switcher.is_open());
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
    assert_eq!(
        c.side.enters,
        enters + 1,
        "one enter when the switcher closes"
    );
    assert!(c.side.enter_keys.is_empty(), "it enters with no key held");
    assert_eq!(last_mods(&c), Some(0), "Alt is up once it is released");

    c.side.key_log.clear();
    keys(&mut h, &[(A, true), (A, false)]);
    settle(&mut h, &mut c);
    assert_eq!(
        keys_heard(&c),
        [(A, true), (A, false)],
        "typing reaches it again"
    );
}

#[test]
fn a_window_of_another_client_picked_in_the_switcher_alone_hears_an_enter() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut ca = h.connect();
    let a = h.map_toplevel(&mut ca, "test.a", 300, 200);
    let mut cb = h.connect();
    h.map_toplevel(&mut cb, "test.b", 300, 200);
    let picked = ca.side.shells[a.shell].surface.clone();
    settle(&mut h, &mut ca);
    settle(&mut h, &mut cb);
    let a_heard = (ca.side.enters, ca.side.leaves);
    let b_leaves = cb.side.leaves;
    keys(&mut h, &[(ALT, true), (TAB, true), (TAB, false)]);
    settle(&mut h, &mut cb);
    assert_eq!(
        cb.side.leaves,
        b_leaves + 1,
        "the focused window hears a leave"
    );

    h.key(ALT, false);
    settle(&mut h, &mut ca);
    settle(&mut h, &mut cb);
    assert_eq!(h.state.focused, Some(a.id));
    assert_eq!(ca.side.keyboard_focus.as_ref(), Some(&picked));
    assert_eq!(
        (ca.side.enters, ca.side.leaves),
        (a_heard.0 + 1, a_heard.1),
        "the picked window hears one enter"
    );
    assert_eq!(
        cb.side.leaves,
        b_leaves + 1,
        "the window left behind hears no second leave"
    );
    assert_eq!(last_mods(&ca), Some(0), "Alt is up");
}

#[test]
fn a_keyboard_bound_under_the_switcher_hears_one_enter_when_it_closes() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "test.a", 300, 200);
    h.map_toplevel(&mut c, "test.b", 300, 200);
    settle(&mut h, &mut c);
    keys(&mut h, &[(ALT, true), (TAB, true), (TAB, false)]);
    settle(&mut h, &mut c);
    let enters = c.side.enters;

    let _second = c.seat().get_keyboard(&c.queue.handle(), ());
    settle(&mut h, &mut c);
    assert_eq!(c.side.enters, enters, "no enter while the switcher is up");
    keys(&mut h, &[(ESC, true), (ESC, false), (ALT, false)]);
    settle(&mut h, &mut c);
    assert_eq!(c.side.enters, enters + 2, "one enter for each keyboard");
}

/// `open` shows a picker over a window with the keyboard; the window hears `want` after Enter.
fn picked_reaches_the_window(open: fn(&mut Harness), want: [(u32, bool); 2]) {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "test.app", 300, 200);
    settle(&mut h, &mut c);
    open(&mut h);
    settle(&mut h, &mut c);
    assert_eq!(c.side.keyboard_focus, None, "the window hears a leave");

    c.side.key_log.clear();
    keys(&mut h, &[(ENTER, true), (ENTER, false)]);
    settle(&mut h, &mut c);
    assert!(
        c.side.keyboard_focus.is_some(),
        "the window has the keyboard back"
    );
    assert_eq!(keys_heard(&c), want);
}

#[test]
fn an_emoji_picked_over_a_window_reaches_it() {
    picked_reaches_the_window(|h| h.state.toggle_emoji(), [(1, true), (1, false)]);
}

#[test]
fn a_clipboard_history_pick_over_a_window_pastes_into_it() {
    const V: u32 = 47;
    picked_reaches_the_window(
        |h| {
            h.state.config.clipboard.history = true;
            let text: std::sync::Arc<[u8]> = std::sync::Arc::from(&b"x"[..]);
            let offers = vec![("text/plain;charset=utf-8".to_string(), text.clone())];
            let kind = crate::cliphistory::Kind::Text("x".into());
            h.state.panels.history.history.push(
                kind,
                text,
                offers,
                reprisefs::dropdata::Mark::Host,
            );
            h.state.toggle_clipview();
        },
        [(V, true), (V, false)],
    );
}

#[test]
fn remote_keys_under_a_local_capture_reach_the_window_without_a_leave() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "test.app", 300, 200);
    settle(&mut h, &mut c);
    let capture = h.state.inputproto.capture.next_id();
    h.state.inputproto.capture.active = Some(crate::inputcapture::Active {
        capture,
        activation_id: 1,
    });
    let heard = (c.side.enters, c.side.leaves);
    c.side.key_log.clear();
    for _ in 0..2 {
        h.remote_key(A, true);
        h.remote_key(A, false);
    }
    settle(&mut h, &mut c);
    assert_eq!(
        keys_heard(&c),
        [(A, true), (A, false), (A, true), (A, false)]
    );
    assert_eq!(
        (c.side.enters, c.side.leaves),
        heard,
        "the window keeps the keyboard"
    );
}

#[test]
fn start_taking_the_keyboard_from_the_window_gives_it_back_with_one_enter() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let window = c.side.shells[t.shell].surface.clone();
    settle(&mut h, &mut c);

    keys(&mut h, &[(SUPER, true), (SUPER, false)]);
    settle(&mut h, &mut c);
    assert!(h.state.key_modes().menus_open, "Start is open");
    assert_eq!(c.side.keyboard_focus, None, "the window hears a leave");

    let enters = c.side.enters;
    keys(&mut h, &[(ESC, true), (ESC, false)]);
    settle(&mut h, &mut c);
    assert!(!h.state.key_modes().menus_open);
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
    assert_eq!(c.side.enters, enters + 1, "one enter when Start closes");
    c.side.key_log.clear();
    keys(&mut h, &[(A, true), (A, false)]);
    settle(&mut h, &mut c);
    assert_eq!(keys_heard(&c), [(A, true), (A, false)]);
}

#[test]
fn a_client_menu_holding_the_keyboard_hears_a_leave_under_start_and_its_window_types_after() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let menu = h.map_popup(&mut c, t, 100, 80);
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&menu.surface));

    keys(&mut h, &[(SUPER, true), (SUPER, false)]);
    settle(&mut h, &mut c);
    assert!(h.state.key_modes().menus_open, "Start is open");
    assert_eq!(c.side.keyboard_focus, None, "the client hears a leave");
    assert!(
        !crate::popupgrab::open(&h.state),
        "the client's menu closed"
    );

    keys(&mut h, &[(ESC, true), (ESC, false)]);
    settle(&mut h, &mut c);
    assert!(
        c.side.keyboard_focus.is_some(),
        "the client has the keyboard back"
    );
    c.side.key_log.clear();
    keys(&mut h, &[(A, true), (A, false)]);
    settle(&mut h, &mut c);
    assert_eq!(keys_heard(&c), [(A, true), (A, false)]);
}

#[test]
fn a_popup_that_takes_every_key_withholds_the_window_and_escape_gives_one_enter() {
    type Open = fn(&mut Harness, crate::window::WindowId);
    let openers: [(&str, &str, Open); 6] = [
        ("Classic Start", "classic", |h, _| {
            h.state.toggle_start_from_keys()
        }),
        ("Glass Start", "glass", |h, _| {
            h.state.toggle_start_from_keys()
        }),
        ("a window menu", "classic", |h, w| {
            h.state.open_window_menu_below(w, false)
        }),
        ("the launcher", "classic", |h, _| h.state.toggle_launcher()),
        ("the overview", "classic", |h, _| h.state.open_overview()),
        ("the calendar", "classic", |h, _| {
            let bar = h.state.bars[0].tree;
            crate::calendarview::clock_press(&mut h.state, bar, (0, 0), 0, false);
        }),
    ];
    for (name, style, open) in openers {
        let toml = format!("startmenu_style = \"{style}\"\n");
        let mut h = Harness::with_config(crate::config::Config::parse(&toml).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let window = c.side.shells[t.shell].surface.clone();
        settle(&mut h, &mut c);
        let (held, enters, leaves) = (seat_focus(&h), c.side.enters, c.side.leaves);

        open(&mut h, t.id);
        settle(&mut h, &mut c);
        let keyboard = h.state.seat.get_keyboard().unwrap();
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
        keys(&mut h, &[(A, true), (A, false)]);
        settle(&mut h, &mut c);
        assert_eq!(keys_heard(&c), [], "{name}: the window hears no key");

        // A search field takes the first Escape to clear what was typed.
        for _ in 0..2 {
            keys(&mut h, &[(ESC, true), (ESC, false)]);
            settle(&mut h, &mut c);
        }
        assert!(!keyboard.is_withheld(), "{name}: Escape closes it");
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window), "{name}");
        assert_eq!(c.side.enters, enters + 1, "{name}: one enter");
        c.side.key_log.clear();
        keys(&mut h, &[(A, true), (A, false)]);
        settle(&mut h, &mut c);
        assert_eq!(
            keys_heard(&c),
            [(A, true), (A, false)],
            "{name}: typing reaches it"
        );
    }
}

#[test]
fn start_from_the_keys_closes_x11_menus() {
    use crate::xwayland::menus::DISMISSES;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "test.app", 300, 200);
    settle(&mut h, &mut c);

    DISMISSES.set(0);
    keys(&mut h, &[(SUPER, true), (SUPER, false)]);
    settle(&mut h, &mut c);
    assert!(h.state.key_modes().menus_open, "Start is open");
    assert_eq!(DISMISSES.get(), 1);
}

#[test]
fn escape_from_start_over_a_bars_closed_menu_gives_the_window_the_keyboard() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let window = c.side.shells[t.shell].surface.clone();
    let mut bar = h.connect();
    let panel = h.map_panel(&mut bar);
    h.click(20.0, 10.0);
    h.roundtrip(&mut bar);
    h.panel_popup(&mut bar, &panel, 120, 90, true);
    settle(&mut h, &mut c);
    assert!(
        crate::popupgrab::open(&h.state),
        "the bar's menu holds the grab"
    );
    assert_eq!(h.state.focused, Some(t.id));

    keys(&mut h, &[(SUPER, true), (SUPER, false)]);
    settle(&mut h, &mut c);
    assert!(h.state.key_modes().menus_open, "Start is open");
    assert!(!crate::popupgrab::open(&h.state), "the bar's menu closed");
    keys(&mut h, &[(ESC, true), (ESC, false)]);
    settle(&mut h, &mut c);
    assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window));
    c.side.key_log.clear();
    keys(&mut h, &[(A, true), (A, false)]);
    settle(&mut h, &mut c);
    assert_eq!(keys_heard(&c), [(A, true), (A, false)]);
}

fn caption(h: &Harness, w: crate::window::WindowId) -> Vec<u32> {
    let frame = h.state.win(w).unwrap().frame[0];
    h.state.scene.buffer_canvas(frame).unwrap()
}

#[test]
fn the_caption_draws_inactive_while_start_holds_the_keys() {
    for look in ["classic", "blue", "glass"] {
        let toml = format!("[appearance]\ninterface = \"{look}\"\n");
        let mut h = Harness::with_config(crate::config::Config::parse(&toml).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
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
            keys(&mut h, &[(ESC, true), (ESC, false)]);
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
            let mut h = Harness::with_config(crate::config::Config::parse(&toml).unwrap());
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "test.app", 300, 200);
            settle(&mut h, &mut c);
            let active = caption(&h, t.id);

            h.state.open_window_menu_below(t.id, from_taskbar);
            settle(&mut h, &mut c);
            let at = format!("{look}, from the taskbar {from_taskbar}");
            assert!(
                h.state.key_modes().menus_open,
                "{at}: the window menu is open"
            );
            assert!(
                h.state.draws_active(t.id),
                "{at}: active under its window menu"
            );
            assert_eq!(
                caption(&h, t.id),
                active,
                "{at}: drawn active under its window menu"
            );

            keys(&mut h, &[(ESC, true), (ESC, false)]);
            settle(&mut h, &mut c);
            assert!(
                !h.state.key_modes().menus_open,
                "{at}: the window menu closed"
            );
            assert!(
                h.state.draws_active(t.id),
                "{at}: active after the menu closed"
            );
            assert_eq!(
                caption(&h, t.id),
                active,
                "{at}: drawn active after the menu closed"
            );
        }
    }
}

#[test]
fn a_keyboard_move_or_size_leaves_its_windows_caption_active() {
    for look in ["classic", "blue", "glass"] {
        for size in [false, true] {
            let toml = format!("[appearance]\ninterface = \"{look}\"\n");
            let mut h = Harness::with_config(crate::config::Config::parse(&toml).unwrap());
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "test.app", 300, 200);
            settle(&mut h, &mut c);
            let active = caption(&h, t.id);

            h.state.open_window_menu_below(t.id, false);
            settle(&mut h, &mut c);
            // The menu's M or S: the key that picks the row leaves the keys withheld.
            let pick = if size { 31 } else { 50 };
            keys(&mut h, &[(pick, true), (pick, false)]);
            settle(&mut h, &mut c);
            let at = format!("{look}, size {size}");
            assert!(h.state.interaction.is_keyboard(), "{at}: under way");
            assert_eq!(
                c.side.keyboard_focus, None,
                "{at}: the window hears no keys"
            );
            assert!(h.state.draws_active(t.id), "{at}: active meanwhile");
            assert_eq!(caption(&h, t.id), active, "{at}: drawn active meanwhile");

            keys(&mut h, &[(ESC, true), (ESC, false)]);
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
            (false, Some(ESC)),
            (false, Some(ENTER)),
            (false, None),
            (true, Some(ESC)),
            (true, Some(ENTER)),
            (true, None),
        ] {
            let toml =
                format!("[appearance]\ninterface = \"{look}\"\n[effects]\nhover_fade = false\n");
            let mut h = Harness::with_config(crate::config::Config::parse(&toml).unwrap());
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "test.app", 300, 200);
            let w = h.state.win(t.id).unwrap();
            let b = w.geom.button_rect(CaptionButton::Close);
            let (x, y) = (w.x + b.x + b.width / 2, w.y + b.y + b.height / 2);
            let close = (f64::from(x), f64::from(y));
            h.pointer_to(close.0, close.1);
            settle(&mut h, &mut c);
            let active = caption(&h, t.id);
            h.pointer_to(1000.0, 600.0);

            h.state.open_window_menu_below(t.id, false);
            settle(&mut h, &mut c);
            let pick = if size { 31 } else { 50 };
            keys(&mut h, &[(pick, true), (pick, false)]);
            settle(&mut h, &mut c);
            let at = format!("{look}, size {size}, key {end:?}, else a click");
            assert!(h.state.interaction.is_keyboard(), "{at}: under way");
            assert_eq!(h.state.win(t.id).unwrap().hot, None, "{at}: no button lit");
            (h.state.seat.get_pointer().unwrap()).set_location(close.into());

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
            let mut h = Harness::with_config(crate::config::Config::parse(&toml).unwrap());
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let next = h.map_toplevel(&mut c, "test.next", 300, 200);
            settle(&mut h, &mut c);
            let active = caption(&h, next.id);
            let moved = h.map_toplevel(&mut c, "test.moved", 300, 200);
            settle(&mut h, &mut c);
            assert!(caption(&h, next.id) != active, "{look}: inactive under it");

            h.state.open_window_menu_below(moved.id, false);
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
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let back = h.map_toplevel(&mut c, "back.app", 300, 200);
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    settle(&mut h, &mut c);
    assert_eq!(h.state.focused, Some(t.id));
    let active = caption(&h, t.id);

    h.state.open_window_menu_below(back.id, true);
    settle(&mut h, &mut c);
    assert!(
        !h.state.draws_active(t.id),
        "inactive under another window's menu"
    );
    assert_ne!(caption(&h, t.id), active, "redrawn inactive");
}

#[test]
fn a_windows_own_menu_and_an_input_methods_grab_leave_its_caption_active() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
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
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    settle(&mut h, &mut c);
    let active = caption(&h, t.id);

    let mut flyout = h.connect();
    let (s, layer) = h.map_exclusive_layer_on(&mut flyout, None, Layer::Top);
    settle(&mut h, &mut c);
    assert_eq!(c.side.keyboard_focus, None, "the window hears a leave");
    assert_eq!(h.state.focused, Some(t.id));
    assert!(!h.state.draws_active(t.id));
    assert_ne!(caption(&h, t.id), active, "redrawn inactive");

    layer.destroy();
    s.destroy();
    h.roundtrip(&mut flyout);
    settle(&mut h, &mut c);
    assert!(
        c.side.keyboard_focus.is_some(),
        "the window has the keys back"
    );
    assert!(h.state.draws_active(t.id));
    assert_eq!(caption(&h, t.id), active, "redrawn active");
}

#[test]
fn a_window_focused_under_a_menu_draws_active_once_the_menu_gives_the_keys_back() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "test.a", 300, 200);
    settle(&mut h, &mut c);
    let a_active = caption(&h, a.id);
    let b = h.map_toplevel(&mut c, "test.b", 300, 200);
    settle(&mut h, &mut c);

    h.state.open_window_menu_below(b.id, false);
    settle(&mut h, &mut c);
    h.state.focus_window(a.id);
    settle(&mut h, &mut c);
    assert_eq!(h.state.focused, Some(a.id));
    assert!(!h.state.draws_active(a.id), "the menu still holds the keys");
    assert_ne!(caption(&h, a.id), a_active);

    h.state.close_menu();
    settle(&mut h, &mut c);
    assert!(h.state.draws_active(a.id));
    assert_eq!(caption(&h, a.id), a_active, "redrawn active");
}

/// The still is taken inside the release, before any idle runs.
#[test]
fn an_area_shot_of_the_focused_window_takes_its_caption_active() {
    use crate::input::BTN_LEFT;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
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
        matches!(
            h.state.shots.taken[..],
            [crate::screenshot::Take::Picked(_)]
        ),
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

    keys(&mut h, &[(A, true), (A, false)]);
    assert!(blinking(&h));
    h.run_for(turn + turn / 2);
    assert!(!h.state.caret.on, "it blinks again");
}
