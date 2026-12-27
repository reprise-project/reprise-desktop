use crate::harness::keys::*;
use smithay::backend::input::InputTime;
use std::os::unix::net::UnixStream;

use super::*;
use crate::harness::Harness;
use crate::input::BTN_LEFT;
use reprisekit::interface::Interface;
use reprisekit::logon::Part;

const POWER: u32 = 116;
const SLEEP: u32 = 142;

/// With no fingerprint reader and no unsaved work, `alone` answering; `linked` puts it under
/// reprise-login and returns the daemon's end of the link.
fn locked_with(
    interface: &str,
    alone: fn() -> bool,
    linked: bool,
) -> (Harness, Option<UnixStream>) {
    let config = format!("[appearance]\ninterface = \"{interface}\"\n");
    let mut h = Harness::with_toml(&config);
    h.output("TEST-1", 1024, 768);
    h.state.lock.helpers.finger = |_| None;
    h.state.lock.helpers.alone = alone;
    h.state.lock.helpers.unsaved = || false;
    let daemon = linked.then(|| {
        let (ours, theirs) = UnixStream::pair().unwrap();
        crate::loginlink::install(&mut h.state, crate::loginlink::LoginLink::from_stream(ours));
        theirs
    });
    lockview::lock(&mut h.state);
    (h, daemon)
}

fn locked_in(interface: &str, alone: fn() -> bool) -> (Harness, Option<UnixStream>) {
    locked_with(interface, alone, true)
}

fn locked(alone: fn() -> bool) -> (Harness, Option<UnixStream>) {
    locked_in("classic", alone)
}

fn part(h: &Harness, part: Part) -> Option<smithay::utils::Point<f64, smithay::utils::Logical>> {
    h.state.lock.console.as_ref()?.part(part)
}

fn press(h: &mut Harness, p: Part) {
    press_from(h, InputSource::Physical, p);
}

fn press_from(h: &mut Harness, source: InputSource, p: Part) {
    let at = part(h, p).unwrap_or_else(|| panic!("{p:?} shows"));
    h.from(source, |s| lockview::button(s, Side::Console, BTN_LEFT, at));
}

fn pick_from(h: &mut Harness, source: InputSource, p: LockPower) {
    h.from(source, |s| pick(s, p, None));
}

/// Waits for the power menu.
fn menu_rows(h: &mut Harness) -> Vec<LockPower> {
    h.until("the power menu opens", menu_open);
    match &h.state.menus[0].kind {
        MenuKind::LockPower { rows, .. } => rows.iter().flatten().copied().collect(),
        _ => unreachable!(),
    }
}

fn message(s: &State) -> Option<String> {
    s.lock.console.as_ref()?.message()
}

fn ending(s: &State) -> bool {
    s.session_fade.fading_out() || s.ending.is_some()
}

fn refused(h: &mut Harness, p: LockPower) {
    h.state.lock.console.as_mut().expect("locked").view.model.message = None;
    pick_from(h, InputSource::Physical, p);
    h.until("the lock says why", |s| message(s).is_some());
    assert_eq!(message(&h.state), Some(kit_tr!("logon-unlock-to-power")));
    assert!(!ending(&h.state), "{p:?} ends nothing");
}

#[test]
fn the_lock_offers_restart_and_turn_off_only_while_the_session_is_alone() {
    use LockPower::*;
    let (mut h, _daemon) = locked(|| true);
    press(&mut h, Part::Power);
    assert_eq!(menu_rows(&mut h), [StandBy, Restart, TurnOff]);
    assert_eq!(message(&h.state), None);
    let (mut h, _daemon) = locked(|| false);
    press(&mut h, Part::Power);
    assert_eq!(menu_rows(&mut h), [StandBy], "another session or autologin");
    assert_eq!(message(&h.state), Some(kit_tr!("logon-unlock-to-power")));
}

#[test]
fn outside_reprise_login_the_lock_offers_only_stand_by() {
    let (mut h, _) = locked_with("classic", || true, false);
    h.state.config.power.poweroff = "true".into();
    press(&mut h, Part::Power);
    assert_eq!(menu_rows(&mut h), [LockPower::StandBy]);
    refused(&mut h, LockPower::TurnOff);
}

#[test]
fn power_from_any_input_but_the_computers_own_reaches_nothing() {
    let (mut h, _daemon) = locked(|| true);
    h.state.config.power.poweroff = "true".into();
    for source in [InputSource::Remote, InputSource::App, InputSource::Other] {
        press_from(&mut h, source, Part::Power);
        h.run_for(20);
        assert!(!menu_open(&h.state), "{source:?} opens no menu");
        pick_from(&mut h, source, LockPower::TurnOff);
        h.run_for(20);
        assert!(!ending(&h.state), "{source:?} ends nothing");
    }
}

#[test]
fn the_computers_power_button_opens_the_menu_and_closes_it() {
    let (mut h, _daemon) = locked(|| true);
    h.tap_key(POWER);
    menu_rows(&mut h);
    h.tap_key(POWER);
    assert!(!menu_open(&h.state));
    h.tap_key(POWER);
    menu_rows(&mut h);
    for open in [true, false] {
        for source in [InputSource::Remote, InputSource::App, InputSource::Other] {
            for down in [true, false] {
                h.from(source, |s| s.handle_key((POWER + 8).into(), down, InputTime::now()));
            }
            h.run_for(20);
            assert_eq!(menu_open(&h.state), open, "{source:?}");
        }
        close(&mut h.state);
    }
    h.state.config.power.power_button = crate::config::PowerAction::Nothing;
    h.tap_key(POWER);
    h.run_for(20);
    assert!(!menu_open(&h.state));
}

#[test]
fn a_press_that_lights_the_locked_computers_screen_runs_no_power_action() {
    use crate::config::PowerAction::*;
    for (key, action, by_client) in [
        (POWER, Ask, false),
        (POWER, Standby, false),
        (POWER, Hibernate, false),
        (POWER, TurnOff, false),
        (POWER, TurnOff, true),
        (SLEEP, Standby, false),
    ] {
        let (mut h, _daemon) = locked(|| true);
        let p = &mut h.state.config.power;
        (p.power_button, p.sleep_button) = (action, action);
        for cmd in [&mut p.standby, &mut p.hibernate, &mut p.poweroff] {
            *cmd = "false".into();
        }
        let tap = |h: &mut Harness| {
            h.from(InputSource::Physical, |s| crate::idle::key_activity(s, (key + 8).into(), true));
            h.tap_key(key);
        };
        // A refusal's box is what the commands of this test come to.
        let acts = |s: &State| menu_open(s) || ending(s) || !s.dialogs.views.is_empty();
        if by_client {
            let out = h.state.scene.outputs()[0].clone();
            h.state.test_power.push((out.clone(), true));
            h.state.set_output_power(&out, false);
        } else {
            crate::idle::screen_off(&mut h.state);
        }
        tap(&mut h);
        h.run_for(20);
        assert!(!acts(&h.state), "{action:?}: the press that lights the screen");
        tap(&mut h);
        h.until("the second press acts", acts);
        crate::crash::not_ending();
    }
}

#[test]
fn a_letter_on_the_lock_menu_picks_no_row() {
    let (mut h, _daemon) = locked(|| true);
    h.state.config.power.reboot = "true".into();
    h.state.config.power.poweroff = "true".into();
    press(&mut h, Part::Power);
    menu_rows(&mut h);
    for code in [KEY_R, KEY_U] {
        h.tap_key(code);
    }
    h.run_for(20);
    assert!(menu_open(&h.state));
    assert!(!ending(&h.state));
}

#[test]
fn a_menu_opened_from_the_keyboard_lights_its_first_row_and_takes_the_buttons_name() {
    let (mut h, _daemon) = locked(|| true);
    while h.state.lock.console.as_ref().unwrap().view.model.focus != Part::Power {
        h.tap_key(KEY_TAB);
    }
    h.tap_key(KEY_ENTER);
    menu_rows(&mut h);
    assert_eq!(h.state.menus[0].hovered, Some(0), "the first row is lit");
    assert!(crate::access::focus_rect(&h.state).is_some(), "a reader hears the row");
    let tree = h.state.menus_access().expect("the menu's tree");
    let menu = (tree.nodes())
        .find(|(_, n)| n.role() == reprisekit::access::accesskit::Role::Menu)
        .map(|(_, n)| n.label().map(str::to_owned));
    assert_eq!(menu, Some(Some(kit_tr!("logon-shut-down"))));
}

#[test]
fn a_menu_opened_by_a_click_lights_no_row() {
    let (mut h, _daemon) = locked(|| true);
    press(&mut h, Part::Power);
    menu_rows(&mut h);
    assert_eq!(h.state.menus[0].hovered, None);
}

#[test]
fn a_turn_off_picked_after_someone_else_logged_on_ends_nothing() {
    let (mut h, _daemon) = locked(|| true);
    press(&mut h, Part::Power);
    menu_rows(&mut h);
    h.state.lock.helpers.alone = || false;
    for p in [LockPower::Restart, LockPower::TurnOff] {
        refused(&mut h, p);
    }
}

#[test]
fn a_turn_off_picked_while_alone_ends_the_session() {
    let (mut h, _daemon) = locked(|| true);
    h.state.config.power.poweroff = "true".into();
    pick_from(&mut h, InputSource::Physical, LockPower::TurnOff);
    h.until("the session ends", ending);
}

#[test]
fn over_unsaved_work_restart_and_turn_off_ask_once_more_with_cancel_as_the_default() {
    type Step = fn(&mut Harness);
    fn asked(s: &State) -> bool {
        (s.menus.iter()).any(|m| matches!(m.kind, MenuKind::LockPower { asked: Some(_), .. }))
    }
    let in_time: Step = |_| crate::harness::clock::advance(CONSENT_ARM);
    let enter: Step = |h| h.tap_key(KEY_ENTER);
    let down: Step = |h| h.tap_key(KEY_DOWN);
    let click: Step = |h| {
        let m = &h.state.menus[0];
        let r = m.layout.rows[2];
        let at = (f64::from(m.x + r.x + r.width / 2), f64::from(m.y + r.y + r.height / 2));
        h.from(InputSource::Physical, |s| {
            lockview::button(s, Side::Console, BTN_LEFT, at.into());
        });
    };
    let critical: Step =
        |h| crate::sessionend::begin_critical(&mut h.state, crate::sessionend::Act::TurnOff);
    /// What is done, whether the session ends then, whether the question is up then.
    type Row<'a> = (&'a str, &'a [Step], bool, bool);
    let rows: [Row; 8] = [
        ("nothing", &[in_time], false, true),
        ("Enter", &[in_time, enter], false, false),
        ("Escape", &[in_time, |h| h.tap_key(KEY_ESC)], false, false),
        ("the power button", &[in_time, |h| h.tap_key(POWER)], false, false),
        ("its row by key", &[in_time, down, enter], true, false),
        ("its row by click", &[in_time, click], true, false),
        ("the second press of a double click", &[click], false, true),
        ("a critical battery", &[critical], true, true),
    ];
    for interface in ["classic", "blue", "glass"] {
        for (row, steps, ends, up) in rows {
            let (mut h, _daemon) = locked_in(interface, || true);
            h.state.lock.helpers.unsaved = || true;
            h.state.config.power.reboot = "true".into();
            h.state.config.power.poweroff = "true".into();
            pick_from(&mut h, InputSource::Physical, LockPower::Restart);
            h.until("the question", asked);
            let tree = h.state.menus_access().expect("the menu's tree");
            let lit = tree.get(tree.focus()).and_then(|n| n.label());
            assert_eq!(lit, Some(kit_tr!("cancel").as_str()), "{interface}, {row}");
            steps.iter().for_each(|step| step(&mut h));
            if ends {
                h.until("the session ends", ending);
            }
            h.run_for(20);
            assert_eq!((ending(&h.state), asked(&h.state)), (ends, up), "{interface}, {row}");
            crate::crash::not_ending();
        }
    }
}

#[test]
fn a_confirmed_turn_off_goes_on_while_an_earlier_end_waits_at_its_box_under_the_lock() {
    let (mut h, _daemon) = locked(|| true);
    h.state.config.power.poweroff = "true".into();
    lockview::unlock(&mut h.state);
    let mut c = h.connect();
    h.map_titled(&mut c, "org.example.Writer", "Report", (400, 300));
    crate::sessionend::begin(&mut h.state, Goal::Restart, Some("true".into()), Origin::Desktop);
    crate::harness::clock::advance(std::time::Duration::from_secs(5));
    h.until("the end's box", |s| !s.dialogs.views.is_empty());
    lockview::lock(&mut h.state);
    pick_from(&mut h, InputSource::Physical, LockPower::TurnOff);
    h.until("the question", menu_open);
    assert!(!h.state.session_fade.fading_out());
    crate::harness::clock::advance(CONSENT_ARM);
    for code in [KEY_DOWN, KEY_ENTER] {
        h.tap_key(code);
    }
    h.until("the session ends", |s| s.session_fade.fading_out());
    assert!(h.state.ending.is_none() && h.state.dialogs.views.is_empty());
    crate::crash::not_ending();
}

#[test]
fn the_glass_locks_power_button_opens_the_menu() {
    let (mut h, _daemon) = locked_in("glass", || true);
    assert_eq!(h.state.config.interface, Interface::Glass);
    press(&mut h, Part::Power);
    assert_eq!(menu_rows(&mut h).len(), 3);
    assert!(!ending(&h.state));
}

#[test]
fn a_key_on_the_open_menu_picks_its_row() {
    let (mut h, _daemon) = locked(|| true);
    press(&mut h, Part::Power);
    menu_rows(&mut h);
    for code in [KEY_DOWN, KEY_ENTER] {
        h.tap_key(code);
    }
    h.until("Stand By's refusal, with no logind", |s| !s.dialogs.views.is_empty());
    let title = &h.state.dialogs.views[0].dialog.title;
    assert_eq!(*title, reprisekit::tr!("pow-act-title-stand-by"));
    assert!(!menu_open(&h.state));
}

#[test]
fn lock_mode_closes_the_power_menu_and_refuses_its_rows() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    h.state.lock.helpers.finger = |_| None;
    h.state.lock.helpers.alone = || true;
    lockview::lock(&mut h.state);
    press(&mut h, Part::Power);
    menu_rows(&mut h);
    let (_portal, _lock) = h.begin_lock_mode(&[(0, 0, 1280, 720, 100)]);
    assert!(!menu_open(&h.state));
    assert_eq!(part(&h, Part::Power), None);
    pick_from(&mut h, InputSource::Physical, LockPower::TurnOff);
    h.run_for(20);
    assert!(!ending(&h.state));
}

#[test]
fn a_locker_taking_over_closes_the_power_menu() {
    let (mut h, _daemon) = locked(|| true);
    press(&mut h, Part::Power);
    menu_rows(&mut h);
    let mut c = h.connect();
    let (_lock, _surface) = h.map_lock_surface(&mut c);
    assert!(!menu_open(&h.state));
}

#[test]
fn a_remote_viewer_driving_the_seat_reaches_no_power() {
    let (mut h, _daemon) = locked(|| true);
    let _peer = h.ei_remote_session();
    assert!(h.state.remote_controlled());
    lockview::redraw(&mut h.state);
    assert_eq!(part(&h, Part::Power), None);
    h.from(InputSource::Physical, |s| open(s, Side::Console));
    h.run_for(20);
    assert!(!menu_open(&h.state));
    h.tap_key(POWER);
    assert_eq!(message(&h.state), Some(kit_tr!("logon-unlock-to-power")));
    h.run_for(20);
    assert!(!menu_open(&h.state));
    pick_from(&mut h, InputSource::Physical, LockPower::TurnOff);
    h.run_for(20);
    assert!(!ending(&h.state));
}

#[test]
fn neither_lock_in_lock_mode_draws_a_power_button() {
    let power = |h: &Harness, side| {
        let l = h.state.lock.on(side).expect("locked");
        l.part(Part::Power).or(l.part(Part::PowerMenu))
    };
    let (h, _daemon) = locked(|| true);
    assert!(power(&h, Side::Console).is_some(), "outside lock mode");
    let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
    lockview::lock_remote(&mut h.state);
    assert_eq!(power(&h, Side::Remote), None, "the remote side's lock");
    assert_eq!(power(&h, Side::Console), None, "the computer's own lock");
}

#[test]
fn the_power_menu_opens_over_the_lock_and_closes_with_it() {
    let (mut h, _daemon) = locked(|| true);
    press(&mut h, Part::Power);
    menu_rows(&mut h);
    assert_eq!(h.state.menus.len(), 1);
    assert!(
        crate::console::tests::under_lock_layer(&h, h.state.menus[0].tree.into()),
        "above the covers"
    );
    lockview::unlock(&mut h.state);
    assert!(h.state.menus.is_empty());
}

#[test]
fn an_autologin_user_or_an_unreadable_login_toml_keeps_restart_off() {
    let dir = crate::harness::scratch_dir("lockpower-autologin");
    let path = dir.join("login.toml");
    assert!(!autologin(&path), "no login.toml");
    std::fs::write(&path, "[login]\nshow_users = true\n").unwrap();
    assert!(!autologin(&path));
    std::fs::write(&path, "[login]\nautologin_user = \"anna\"\n").unwrap();
    assert!(autologin(&path));
    std::fs::create_dir(dir.join("dir")).unwrap();
    assert!(autologin(&dir.join("dir")), "a read that fails");
}

#[test]
fn a_power_menu_with_no_rows_draws_no_power_button() {
    let power = |h: &Harness| {
        let l = h.state.lock.console.as_ref().expect("locked");
        l.part(Part::Power).or(l.part(Part::PowerMenu))
    };
    for interface in ["classic", "blue", "glass"] {
        let (mut h, _) = locked_with(interface, || true, false);
        assert!(power(&h).is_some(), "{interface}: Stand By alone");
        h.state.config.power.standby = " ".into();
        lockview::redraw(&mut h.state);
        assert_eq!(power(&h), None, "{interface}: no Stand By, no reprise-login");
        let (mut h, _daemon) = locked_in(interface, || false);
        h.state.config.power.standby = String::new();
        lockview::redraw(&mut h.state);
        assert!(power(&h).is_some(), "{interface}: Restart and Turn Off may be offered");
    }
}
