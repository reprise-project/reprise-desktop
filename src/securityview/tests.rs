use super::*;
use crate::harness::Harness;
use crate::inputproto::InputSource;
use reprisekit::interface::Interface;

const CTRL: u32 = 29;
const ALT: u32 = 56;
const DELETE: u32 = 111;
const END: u32 = 107;
const ESC: u32 = 1;
const A: u32 = 30;

fn chord(h: &mut Harness) {
    for k in [CTRL, ALT, DELETE] {
        h.key(k, true);
    }
    for k in [DELETE, ALT, CTRL] {
        h.key(k, false);
    }
    h.dispatch();
}

fn model(h: &Harness) -> &Security {
    &h.state.security.shown.as_ref().expect("the page is up").model
}

fn covers(h: &Harness) -> Vec<(String, bool)> {
    let s = h.state.security.shown.as_ref().expect("the page is up");
    (s.covers.iter()).map(|c| (c.output.name(), c.screen.is_some())).collect()
}

#[test]
fn ctrl_alt_delete_covers_every_output_takes_the_keys_and_escape_gives_them_back() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "app", 300, 200);
    h.pointer_to(100.0, 100.0);
    chord(&mut h);
    assert_eq!(
        covers(&h),
        [("TEST-1".into(), true), ("TEST-2".into(), false)],
        "the page on the output under the pointer, its backdrop on the other"
    );
    assert_eq!(model(&h).focus, Part::Item(Item::Lock));
    assert!(!h.state.desktop_locked(), "the page locks nothing");
    h.roundtrip(&mut c);
    c.side.keys.clear();
    h.key(A, true);
    h.key(A, false);
    h.roundtrip(&mut c);
    assert!(c.side.keys.is_empty(), "the page took the press and its release");
    h.key(ESC, true);
    h.key(ESC, false);
    h.dispatch();
    assert!(!h.state.security.is_open(), "Escape closes it");
    c.side.keys.clear();
    h.key(A, true);
    h.key(A, false);
    h.roundtrip(&mut c);
    assert_eq!(c.side.keys, [(A, true), (A, false)], "the window hears A again");
}

#[test]
fn ctrl_alt_end_opens_the_page_from_a_remote_client_only() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "app", 300, 200);
    ctrl_alt_end(&mut h, InputSource::Physical);
    assert!(!h.state.security.is_open(), "the computer's own Ctrl+Alt+End");
    h.roundtrip(&mut c);
    assert!(c.side.keys.contains(&(END, true)), "the window hears the computer's End");
    ctrl_alt_end(&mut h, InputSource::App);
    assert!(!h.state.security.is_open(), "a program's Ctrl+Alt+End");
    ctrl_alt_end(&mut h, InputSource::Remote);
    assert!(h.state.security.is_open(), "a remote client's Ctrl+Alt+End");
}

fn ctrl_alt_end(h: &mut Harness, source: InputSource) {
    let keys = [(CTRL, true), (ALT, true), (END, true), (END, false), (ALT, false), (CTRL, false)];
    for (code, pressed) in keys {
        h.from(source, |s| {
            s.handle_key((code + 8).into(), pressed, smithay::backend::input::InputTime::now())
        });
    }
}

fn assert_disconnects(h: &mut Harness) {
    let m = model(h);
    assert!(m.live(Part::Item(Item::Disconnect)));
    assert!(m.stops().contains(&Part::Item(Item::Disconnect)));
    assert!(!m.stops().contains(&Part::Item(Item::SwitchUser)));
    let e = h.state.security.shown.as_mut().map(|s| s.model.key(Key::Letter('d')));
    act(&mut h.state, e);
    assert!(!h.state.security.is_open());
    assert!(h.state.console_locked());
    assert_eq!(h.state.ended_clients, [crate::console::ClientsEnd::Disconnect]);
}

#[test]
fn a_lock_mode_remote_is_offered_disconnect_for_switch_user() {
    let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
    crate::power::report(&mut h.state, crate::power::Report::GreeterSwitch);
    ctrl_alt_end(&mut h, InputSource::Remote);
    assert_disconnects(&mut h);
}

#[test]
fn a_remote_driving_a_session_off_the_seat_is_offered_disconnect_for_switch_user() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.lock.helpers.finger = |_| None;
    crate::power::report(&mut h.state, crate::power::Report::GreeterSwitch);
    let _peer = h.ei_remote_session();
    crate::lockview::seat_away(&mut h.state, true);
    ctrl_alt_end(&mut h, InputSource::Remote);
    assert!(!h.state.console_locked(), "the unlocked session opens it");
    assert_disconnects(&mut h);
}

#[test]
fn switch_user_is_greyed_without_reprise_login() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    open(&mut h.state);
    assert!(model(&h).greyed.contains(&Item::SwitchUser));
    assert!(!model(&h).live(Part::Item(Item::SwitchUser)));
}

#[test]
fn lock_locks_the_session_and_the_page_goes() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    open(&mut h.state);
    key(&mut h.state, keys::KEY_Return, 0);
    h.dispatch();
    assert!(!h.state.security.is_open());
    assert!(h.state.desktop_locked());
}

#[test]
fn log_off_opens_the_log_off_box_and_cancel_only_closes() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    open(&mut h.state);
    press(&mut h.state, Some(Part::Cancel), BTN_LEFT);
    assert!(!h.state.security.is_open());
    assert!(h.state.dialogs.views.is_empty());
    open(&mut h.state);
    key(&mut h.state, u32::from('o'), keys::MOD_ALT);
    h.dispatch();
    assert!(!h.state.security.is_open());
    assert_eq!(h.state.dialogs.views.len(), 1, "the Log Off box");
}

#[test]
fn the_power_button_opens_stand_by_restart_and_turn_off_over_the_page() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.config.power.standby = "true".into();
    open(&mut h.state);
    press(&mut h.state, Some(Part::Power), BTN_LEFT);
    let rows: Vec<_> = (h.state.menus.iter())
        .map(|m| match &m.kind {
            MenuKind::SecurityPower(rows) => rows.clone(),
            _ => Vec::new(),
        })
        .collect();
    let all = vec![LockPower::StandBy, LockPower::Restart, LockPower::TurnOff];
    assert_eq!(rows, [all]);
    assert!(h.state.security.is_open(), "the page stays under its menu");
}

#[test]
fn alt_f4_over_the_power_menu_closes_no_window_under_the_page() {
    const F4: u32 = 62;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "app", 300, 200);
    h.pointer_to(100.0, 100.0);
    chord(&mut h);
    press(&mut h.state, Some(Part::Power), BTN_LEFT);
    assert_eq!(h.state.menus.len(), 1, "the power menu");
    h.key(ALT, true);
    h.key(F4, true);
    h.key(F4, false);
    h.key(ALT, false);
    h.dispatch();
    h.roundtrip(&mut c);
    assert!(c.side.closes.is_empty(), "no close request reaches the window");
    assert!(h.state.security.is_open());
}

#[test]
fn a_reader_finds_the_page_titled_with_its_focus_on_lock() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    open(&mut h.state);
    let tree = access(&h.state).expect("a tree while up");
    let focus = tree.get(tree.focus()).expect("the focused node");
    assert_eq!(
        tree.name_of(focus),
        Some(reprisekit::text::split_mnemonic(&reprisekit::kit_tr!("security-lock")).0)
    );
    hide(&mut h.state);
    assert!(access(&h.state).is_none());
}

#[test]
fn a_reader_finds_lock_where_it_is_drawn_on_the_second_screen() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let two = h.output("TEST-2", 800, 600);
    let b = h.state.layout_box(Some(&two));
    h.pointer_to(f64::from(b.x + 100), 100.0);
    open(&mut h.state);
    h.dispatch();
    let s = h.state.security.shown.as_ref().expect("the page is up");
    let lock = s.layout.rect(Part::Item(Item::Lock)).expect("Lock is laid out");
    assert!(b.contains(lock.x, lock.y), "Lock is drawn on TEST-2");
    let tree = access(&h.state).expect("a tree while up");
    let r = tree.focus_bounds().expect("Lock has bounds");
    assert_eq!(
        (r.x0, r.y0, r.x1, r.y1),
        (f64::from(lock.x), f64::from(lock.y), f64::from(lock.right()), f64::from(lock.bottom())),
        "a reader finds Lock at its drawn rect"
    );
}

#[test]
fn losing_a_backdrop_output_closes_the_page() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let two = h.output("TEST-2", 1024, 768);
    h.pointer_to(100.0, 100.0);
    open(&mut h.state);
    h.state.scene.remove_output(&two);
    h.state.output_removed(&two);
    h.dispatch();
    assert!(!h.state.security.is_open());
}

#[test]
fn an_interface_switch_draws_the_page_again_in_the_new_look() {
    let mut h = Harness::new();
    let o = h.output("TEST-1", 1024, 768);
    (h.state).set_wallpaper(Some(std::path::Path::new("reprise:tarn/blue")));
    h.until("the wallpaper shows", |s| s.wallpaper_ready(&o));
    h.pointer_to(100.0, 100.0);
    open(&mut h.state);
    let mut cfg = h.state.config.clone();
    cfg.interface = Interface::Glass;
    crate::configwatch::reload(&mut h.state, cfg);
    h.dispatch();
    assert_eq!(model(&h).interface, Interface::Glass);
    let s = h.state.security.shown.as_ref().expect("the page is up");
    let c = &s.covers[0];
    let (wall, screen) = (c.wall.expect("a wall").into(), c.screen.expect("the page").into());
    let order = h.state.scene.children(c.tree);
    let at = |n| order.iter().position(|&o| o == n);
    assert!(at(wall) < at(screen), "Glass's wallpaper under the page");
    assert!(
        (h.state.scene.outputs_drawing(&[c.rect.into()])).is_empty(),
        "the opaque wallpaper hides the backdrop"
    );
}

#[test]
fn the_page_underlines_its_access_keys_when_opened_by_key_and_after_alt() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.pointer_to(100.0, 100.0);
    chord(&mut h);
    assert!(model(&h).underlined, "Ctrl+Alt+Delete opens it from the keyboard");
    h.key(ESC, true);
    h.key(ESC, false);
    h.dispatch();
    h.click(500.0, 300.0);
    open(&mut h.state);
    assert!(!model(&h).underlined, "opened after a click");
    h.key(ALT, true);
    h.key(ALT, false);
    h.dispatch();
    assert!(model(&h).underlined, "Alt brings them out");
    assert!(h.state.security.is_open());
}

#[test]
fn meta_l_and_a_key_under_a_held_alt_underline_the_page() {
    const X: u32 = 45;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.click(500.0, 300.0);
    open(&mut h.state);
    assert!(!model(&h).underlined, "opened after a click");
    key(&mut h.state, keys::KEY_Meta_L, keys::MOD_SHIFT);
    assert!(model(&h).underlined, "Meta_L, the Alt key under Shift, brings them out");
    h.key(ESC, true);
    h.key(ESC, false);
    h.dispatch();
    h.key(ALT, true);
    h.click(500.0, 300.0);
    open(&mut h.state);
    assert!(!model(&h).underlined, "opened after a click with Alt held");
    h.key(X, true);
    h.key(X, false);
    h.dispatch();
    assert!(model(&h).underlined, "a key under the held Alt brings them out");
    assert!(h.state.security.is_open());
    h.key(ALT, false);
}

#[test]
fn a_hover_draws_the_pages_own_output_alone() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    h.pointer_to(100.0, 100.0);
    open(&mut h.state);
    crate::backend::take_asked_outputs();
    hover(&mut h.state, Some(Part::Item(Item::TaskManager)));
    assert_eq!(crate::backend::take_asked_outputs(), ["TEST-1"]);
}

#[test]
fn closing_the_page_drops_blues_backdrop_unless_a_lock_shows_it_too() {
    use reprisekit::blue::logon::kept_art;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.config.interface = Interface::Blue;
    open(&mut h.state);
    assert!(kept_art() > 0, "kept between two hovers");
    hide(&mut h.state);
    assert_eq!(kept_art(), 0);
    let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
    h.state.config.interface = Interface::Blue;
    h.from(InputSource::Remote, open);
    h.from(InputSource::Remote, hide);
    assert!(kept_art() > 0, "the computer's own lock still draws it");
}
