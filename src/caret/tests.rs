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

/// Turns of the loop, then the client reads what it was sent.
fn settle(h: &mut Harness, c: &mut TestClient) {
    h.dispatch();
    h.roundtrip(c);
}

/// The last modifier mask `c` heard.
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

/// `open` shows a picker over a window holding the keyboard, and Enter picks in it: the window
/// hears `want`.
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
            h.state
                .panels
                .history
                .history
                .push(kind, text, offers, false);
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
