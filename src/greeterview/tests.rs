use super::*;
use crate::compositor::Host;
use crate::config::{Action, Keybind};
use crate::harness::Harness;
use crate::keys::{KEY_Delete, KEY_r, MOD_ALT, MOD_CTRL};
use reprisekit::logon::Part;
use reprisekit::raster::Canvas;
use repriselogin::greeter::{ErrorKind, GreeterRequest};
use zeroize::Zeroizing;

const RIGHT: u32 = 0x111;
const LEFTMETA: u32 = 125;
const LEFTCTRL: u32 = 29;
const LEFTALT: u32 = 56;
const KEY_R: u32 = 19;
const ENTER: u32 = 28;
const DELETE: u32 = 111;

fn greeter() -> Harness {
    let mut config = crate::config::Config {
        base: repriseconf::config::Config {
            terminal: "true".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    config.keybinds.push(Keybind {
        mods: MOD_CTRL | MOD_ALT,
        trigger: crate::config::Trigger::Key(KEY_Delete),
        action: Action::Run,
    });
    let mut h = Harness::with_host(config, Host::Greeter);
    h.output("TEST-1", 1024, 768);
    h
}

fn chord(h: &mut Harness, keys: &[u32]) {
    for &k in keys {
        h.key(k, true);
    }
    for &k in keys.iter().rev() {
        h.key(k, false);
    }
}

#[test]
fn keybinds_never_fire_in_the_greeter() {
    let mut h = greeter();
    chord(&mut h, &[LEFTMETA]);
    chord(&mut h, &[LEFTMETA, KEY_R]);
    chord(&mut h, &[LEFTMETA, ENTER]);
    chord(&mut h, &[LEFTCTRL, LEFTALT, DELETE]);
    assert!(h.state.menus.is_empty(), "no Start menu");
    assert!(h.state.start_panel.is_none(), "no Start panel");
    assert!(h.state.dialogs.views.is_empty(), "no Run dialog");
    assert!(h.state.launcher.is_none(), "no launcher");
    let keys = h
        .state
        .greeter
        .heard
        .iter()
        .filter(|e| matches!(e, Heard::Key(_)))
        .count();
    assert_eq!(keys, 8, "the login screen hears every press");
    assert!(
        h.state.greeter.heard.contains(&Heard::Key(vec![KEY_r])),
        "Super+R reaches the login screen as r"
    );
}

#[test]
fn a_right_press_goes_to_the_login_screen_not_the_desktop() {
    let mut h = greeter();
    h.pointer_to(500.0, 400.0);
    h.button(RIGHT, true);
    h.button(RIGHT, false);
    assert_eq!(h.state.greeter.heard, vec![Heard::Button(RIGHT)]);
    assert!(h.state.menus.is_empty(), "no desktop menu");
}

const KEY_A: u32 = 30;
const KEY_N: u32 = 49;
const KEY_P: u32 = 25;
const KEY_W: u32 = 17;
const KEY_4: u32 = 5;
const KEY_2: u32 = 3;
const BACKSPACE: u32 = 14;
const CAPSLOCK: u32 = 58;
const LEFTSHIFT: u32 = 42;
const POWER: u32 = 116;
const DOWN: u32 = 108;
const TAB: u32 = 15;
const SPACE: u32 = 57;
const ESC: u32 = 1;

/// reprise-login's end of the greeter link.
struct Daemon(std::os::unix::net::UnixStream);

impl Daemon {
    fn heard(&mut self) -> repriselogin::greeter::GreeterRequest {
        repriselogin::frame::read_msg(&mut self.0).expect("a request from the greeter")
    }

    fn says(&mut self, h: &mut Harness, reply: GreeterReply) {
        repriselogin::frame::write_msg(&mut self.0, &reply).unwrap();
        h.run_for(30);
    }
}

fn user(name: &str) -> repriselogin::greeter::UserEntry {
    repriselogin::greeter::UserEntry {
        name: name.into(),
        real_name: String::new(),
        picture: None,
        note: None,
    }
}

/// A greeter in `interface` with `users`, linked to a fake reprise-login.
fn login_with(
    interface: repriselogin::Interface,
    users: Vec<repriselogin::greeter::UserEntry>,
    tune: impl FnOnce(&mut crate::config::Config),
) -> (Harness, Daemon) {
    let greeting = Greeting {
        interface,
        show_users: true,
        users,
        last_user: None,
        recent_user: None,
        keyboard: Default::default(),
        notice: None,
        outputs: Vec::new(),
        background: None,
        animation: true,
        color_scheme: None,
        high_contrast: None,
    };
    let mut config = crate::greeter::config_from(&greeting);
    // Glass's wallpaper draws on a thread into the cache; the screen is what these tests read.
    config.wallpaper.image = None;
    tune(&mut config);
    let mut h = Harness::with_host(config, Host::Greeter);
    crate::logonview::hold_clock();
    h.output("TEST-1", 1024, 768);
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    theirs
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let link = crate::greeterlink::GreeterLink::from_stream(ours);
    h.state.greeter_link = Some(link.tx().unwrap());
    link.register(&h.state.handle).unwrap();
    setup(&mut h.state, greeting);
    (h, Daemon(theirs))
}

fn login(interface: repriselogin::Interface) -> (Harness, Daemon) {
    login_with(interface, Vec::new(), |_| {})
}

fn model(h: &Harness) -> &Logon {
    &h.state
        .greeter
        .login
        .as_ref()
        .expect("the login screen")
        .view
        .model
}

fn tap(h: &mut Harness, keys: &[u32]) {
    for &k in keys {
        h.key(k, true);
        h.key(k, false);
    }
}

fn click_part(h: &mut Harness, part: Part) {
    let g = h.state.greeter.login.as_ref().unwrap();
    let r = g
        .view
        .layout
        .as_ref()
        .unwrap()
        .rect(part)
        .expect("the part is laid out");
    h.click((r.x + r.width / 2) as f64, (r.y + r.height / 2) as f64);
}

fn secret(text: &str) -> GreeterReply {
    GreeterReply::AuthMessage {
        kind: repriselogin::greeter::AuthKind::Secret,
        text: text.into(),
    }
}

fn answered(text: &str) -> repriselogin::greeter::GreeterRequest {
    repriselogin::greeter::GreeterRequest::PostAuthResponse {
        response: Some(Zeroizing::new(text.into())),
    }
}

#[test]
fn alt_on_the_login_screen_underlines_the_labels_and_types_nothing() {
    let (mut h, _d) = login(repriselogin::Interface::Classic);
    assert!(!model(&h).underlined);
    tap(&mut h, &[LEFTALT]);
    assert!(model(&h).underlined, "Alt brings out the underlines");
    assert_eq!(model(&h).name.text(), "");
}

#[test]
fn a_chord_on_the_login_screen_leaves_a_sequence_waiting() {
    const KEY_X: u32 = 45;
    const KEY_B: u32 = 48;
    let table = crate::compose::table_of("<a> <b> : \"é\" eacute\n");
    for part in [Part::Name, Part::Password] {
        for held in [LEFTCTRL, LEFTALT, LEFTMETA] {
            let (mut h, _d) = login(repriselogin::Interface::Classic);
            if part == Part::Password {
                tap(&mut h, &[KEY_N, ENTER]);
            }
            assert_eq!(model(&h).focus, part);
            view(&mut h).compose = Some(crate::compose::Compose::over(&table));
            tap(&mut h, &[KEY_A]);
            chord(&mut h, &[held, KEY_X]);
            tap(&mut h, &[KEY_B]);
            let m = model(&h);
            let typed = match part {
                Part::Password => m.password.text(),
                _ => m.name.text(),
            };
            assert_eq!(typed, "é", "{part:?}: a, {held} with X, b");
        }
    }
}

/// Classic with "anna" and "pw" typed and sent, the password prompt answered.
fn logged_in() -> (Harness, Daemon) {
    let (mut h, mut d) = login(repriselogin::Interface::Classic);
    tap(
        &mut h,
        &[KEY_A, KEY_N, KEY_N, KEY_A, ENTER, KEY_P, KEY_W, ENTER],
    );
    assert_eq!(
        d.heard(),
        repriselogin::greeter::GreeterRequest::CreateSession {
            user: "anna".into()
        }
    );
    d.says(&mut h, secret("Password:"));
    assert_eq!(d.heard(), answered("pw"));
    (h, d)
}

#[test]
fn typing_a_name_and_password_and_enter_sends_create_session() {
    let (h, _d) = logged_in();
    assert!(model(&h).busy, "the screen says Verifying...");
    assert_eq!(
        model(&h).password.text(),
        "",
        "the sent password leaves the field"
    );
}

#[test]
fn a_later_prompt_is_answered_from_the_field() {
    let (mut h, mut d) = logged_in();
    d.says(&mut h, secret("Token:"));
    assert_eq!(
        model(&h).prompt.as_ref().map(|p| p.text.as_str()),
        Some("Token:")
    );
    assert!(!model(&h).busy);
    tap(&mut h, &[KEY_4, KEY_2, ENTER]);
    assert_eq!(d.heard(), answered("42"));
}

#[test]
fn the_greeter_stops_after_start_session_succeeds() {
    let (mut h, mut d) = logged_in();
    d.says(&mut h, GreeterReply::Success);
    assert_eq!(
        d.heard(),
        repriselogin::greeter::GreeterRequest::StartSession
    );
    assert!(!h.state.greeter.login.as_ref().unwrap().started);
    d.says(&mut h, GreeterReply::Success);
    assert!(h.state.greeter.login.as_ref().unwrap().started);
    assert!(!h.state.greeter.lost, "the greeter exits 0");
}

#[test]
fn an_incorrect_password_says_so_and_empties_the_field() {
    let (mut h, mut d) = logged_in();
    d.says(
        &mut h,
        GreeterReply::Error {
            kind: ErrorKind::Auth,
            text: "Authentication failure".into(),
        },
    );
    let m = model(&h);
    assert_eq!(
        m.message.as_deref(),
        Some(logon::text::incorrect().as_str())
    );
    assert!(m.password.text().is_empty());
    assert!(!m.busy);
    assert_eq!(m.name.text(), "anna");
}

#[test]
fn a_lockout_note_stays_on_screen_after_the_failure() {
    let (mut h, mut d) = logged_in();
    let locked = "The account is locked due to 3 failed logins.";
    d.says(
        &mut h,
        GreeterReply::AuthMessage {
            kind: repriselogin::greeter::AuthKind::Error,
            text: locked.into(),
        },
    );
    assert_eq!(
        d.heard(),
        repriselogin::greeter::GreeterRequest::PostAuthResponse { response: None }
    );
    d.says(
        &mut h,
        GreeterReply::Error {
            kind: ErrorKind::Auth,
            text: "Authentication failure".into(),
        },
    );
    assert_eq!(model(&h).message.as_deref(), Some(locked));
    assert!(!model(&h).busy);
}

#[test]
fn an_account_refused_after_its_password_shows_pams_text() {
    let (mut h, mut d) = logged_in();
    d.says(
        &mut h,
        GreeterReply::Error {
            kind: ErrorKind::Account,
            text: "User account has expired".into(),
        },
    );
    assert_eq!(
        model(&h).message.as_deref(),
        Some("User account has expired")
    );
    assert!(model(&h).password.text().is_empty());
}

#[test]
fn a_login_that_cannot_run_shows_a_fixed_text_and_not_the_daemons() {
    for (kind, text) in [
        (ErrorKind::Failed, "no free VT for a session"),
        (ErrorKind::Refused, "another login is in progress"),
    ] {
        let (mut h, mut d) = logged_in();
        d.says(
            &mut h,
            GreeterReply::Error {
                kind,
                text: text.into(),
            },
        );
        assert_eq!(
            model(&h).message.as_deref(),
            Some(logon::text::failed().as_str()),
            "{kind:?}"
        );
    }
}

#[test]
fn a_later_greeting_brings_the_tiles_notes_up_to_date() {
    let mut anna = user("anna");
    anna.note = Some(Note::LoggedOn);
    let (mut h, mut d) = login_with(
        repriselogin::Interface::Blue,
        vec![anna, user("bob")],
        |_| {},
    );
    assert_eq!(model(&h).users[0].note, Some(UserNote::LoggedOn));
    let fresh = Greeting {
        interface: repriselogin::Interface::Blue,
        show_users: true,
        users: vec![user("anna"), user("bob")],
        last_user: None,
        recent_user: None,
        keyboard: Default::default(),
        notice: None,
        outputs: Vec::new(),
        background: None,
        animation: true,
        color_scheme: None,
        high_contrast: None,
    };
    d.says(&mut h, GreeterReply::Greeting(fresh));
    assert_eq!(model(&h).users[0].note, None, "anna logged off");
}

#[test]
fn a_later_greeting_adds_and_removes_tiles_as_accounts_come_and_go() {
    let (mut h, mut d) = login_with(
        repriselogin::Interface::Blue,
        vec![user("anna"), user("bob")],
        |_| {},
    );
    let greeting = |users| Greeting {
        interface: repriselogin::Interface::Blue,
        show_users: true,
        users,
        last_user: None,
        recent_user: None,
        keyboard: Default::default(),
        notice: None,
        outputs: Vec::new(),
        background: None,
        animation: true,
        color_scheme: None,
        high_contrast: None,
    };
    let names =
        |h: &Harness| -> Vec<String> { model(h).users.iter().map(|u| u.name.clone()).collect() };
    d.says(
        &mut h,
        GreeterReply::Greeting(greeting(vec![user("anna"), user("bob"), user("carl")])),
    );
    assert_eq!(names(&h), ["anna", "bob", "carl"]);
    d.says(&mut h, GreeterReply::Greeting(greeting(vec![user("carl")])));
    assert_eq!(names(&h), ["carl"]);
    assert_eq!(model(&h).screen, logon::Screen::Tiles);
}

#[test]
fn a_list_held_back_by_a_check_reaches_the_screen_once_the_check_fails() {
    let glass = repriselogin::Interface::Glass;
    let (mut h, mut d) = login_with(glass, vec![user("anna"), user("bob")], |_| {});
    tap(&mut h, &[KEY_P, KEY_W, ENTER]);
    assert_eq!(
        d.heard(),
        repriselogin::greeter::GreeterRequest::CreateSession {
            user: "anna".into()
        }
    );
    d.says(&mut h, secret("Password:"));
    assert_eq!(d.heard(), answered("pw"));
    d.says(
        &mut h,
        GreeterReply::Greeting(Greeting {
            interface: glass,
            show_users: true,
            users: vec![user("bob")],
            last_user: None,
            recent_user: None,
            keyboard: Default::default(),
            notice: None,
            outputs: Vec::new(),
            background: None,
            animation: true,
            color_scheme: None,
            high_contrast: None,
        }),
    );
    assert_eq!(model(&h).users.len(), 2, "anna's check is in flight");
    d.says(
        &mut h,
        GreeterReply::Error {
            kind: ErrorKind::Auth,
            text: "Authentication failure".into(),
        },
    );
    let m = model(&h);
    assert_eq!(
        m.users.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(),
        ["bob"]
    );
    assert_eq!(m.screen, logon::Screen::Tiles);
}

#[test]
fn a_greeting_brought_by_switch_user_opens_on_the_tiles_at_the_locked_tile_it_left() {
    let mut anna = user("anna");
    anna.note = Some(Note::Locked);
    let users = vec![user("bob"), anna];
    let glass = repriselogin::Interface::Glass;
    let (mut h, mut d) = login_with(glass, vec![user("bob"), user("anna")], |_| {});
    assert_eq!(model(&h).screen, logon::Screen::Tile(0));
    let switched = Greeting {
        interface: glass,
        show_users: true,
        users,
        last_user: Some("anna".into()),
        recent_user: Some("anna".into()),
        keyboard: Default::default(),
        notice: Some(Notice::SwitchUser),
        outputs: Vec::new(),
        background: None,
        animation: true,
        color_scheme: None,
        high_contrast: None,
    };
    d.says(&mut h, GreeterReply::Greeting(switched.clone()));
    let shown = |h: &Harness| (model(h).screen, model(h).focus);
    assert_eq!(
        shown(&h),
        (logon::Screen::Tiles, Part::Tile(1)),
        "the running screen"
    );
    assert_eq!(model(&h).users[1].note, Some(UserNote::Locked));
    setup(&mut h.state, switched);
    assert_eq!(
        shown(&h),
        (logon::Screen::Tiles, Part::Tile(1)),
        "a new screen, not the last user's tile"
    );
}

/// Glass's first screen for `users`, `last` having used the console last: reprise-login names
/// them `last_user` only while they have no session.
fn glass_screen(users: Vec<UserEntry>, last: &str, notice: Option<Notice>) -> Logon {
    let running = users.iter().any(|u| u.name == last && u.note.is_some());
    let g = Greeting {
        interface: repriselogin::Interface::Glass,
        show_users: true,
        users,
        last_user: (!running).then(|| last.into()),
        recent_user: Some(last.into()),
        keyboard: Default::default(),
        notice,
        outputs: Vec::new(),
        background: None,
        animation: true,
        color_scheme: None,
        high_contrast: None,
    };
    screen(&g, Interface::Glass)
}

fn noted(name: &str, note: Note) -> UserEntry {
    UserEntry {
        note: Some(note),
        ..user(name)
    }
}

#[test]
fn after_a_log_off_glass_opens_on_every_tile_while_another_session_waits() {
    let m = glass_screen(vec![user("bob"), noted("anna", Note::Locked)], "bob", None);
    assert_eq!((m.screen, m.focus), (logon::Screen::Tiles, Part::Tile(0)));
    assert_eq!(m.users[1].note, Some(UserNote::Locked));
    assert_eq!(m.user(), None, "the tiles alone log nobody on");
}

#[test]
fn the_last_users_own_session_keeps_glass_on_one_tile() {
    let m = glass_screen(vec![user("bob"), noted("anna", Note::Remote)], "anna", None);
    assert!(matches!(m.screen, logon::Screen::Tile(_)), "{:?}", m.screen);
}

#[test]
fn a_session_that_ended_early_keeps_glass_on_its_tile_with_the_notice() {
    let users = vec![user("bob"), noted("anna", Note::Locked)];
    let m = glass_screen(users, "bob", Some(Notice::SessionEndedEarly));
    assert_eq!(m.screen, logon::Screen::Tile(0));
    assert_eq!(m.message, Some(logon::text::session_ended_early()));
}

#[test]
fn replies_once_the_link_is_lost_change_nothing() {
    let (mut h, mut d) = logged_in();
    d.0.shutdown(std::net::Shutdown::Read).unwrap();
    let note = GreeterReply::AuthMessage {
        kind: repriselogin::greeter::AuthKind::Info,
        text: "Password expires in 3 days".into(),
    };
    let error = GreeterReply::Error {
        kind: ErrorKind::Auth,
        text: "Authentication failure".into(),
    };
    repriselogin::frame::write_msg(&mut d.0, &note).unwrap();
    repriselogin::frame::write_msg(&mut d.0, &error).unwrap();
    h.run_for(30);
    assert!(
        h.state.greeter.lost,
        "the note's acknowledgement could not be sent"
    );
    assert!(model(&h).busy, "still Verifying...");
    assert_eq!(
        model(&h).message.as_deref(),
        Some("Password expires in 3 days"),
        "the error after the loss is not shown"
    );
}

fn turned_off() -> (Harness, Daemon) {
    let (mut h, mut d) = login(repriselogin::Interface::Classic);
    click_part(&mut h, Part::Power);
    assert_eq!(h.state.dialogs.views.len(), 1, "the Turn Off dialog");
    tap(&mut h, &[ENTER]);
    assert_eq!(
        d.heard(),
        repriselogin::greeter::GreeterRequest::Power {
            action: PowerAction::PowerOff
        }
    );
    assert!(h.state.dialogs.views.is_empty());
    (h, d)
}

#[test]
fn turn_off_from_the_dialog_sends_power_off() {
    turned_off();
}

#[test]
fn a_refused_power_shows_why() {
    let (mut h, mut d) = turned_off();
    d.says(
        &mut h,
        GreeterReply::Error {
            kind: ErrorKind::Refused,
            text: "other users are logged on".into(),
        },
    );
    assert_eq!(
        model(&h).message.as_deref(),
        Some(logon::text::power_refused().as_str())
    );
}

#[test]
fn a_failed_power_shows_a_fixed_message_and_not_loginds_text() {
    let (mut h, mut d) = turned_off();
    d.says(
        &mut h,
        GreeterReply::Error {
            kind: ErrorKind::Failed,
            text: "org.freedesktop.DBus.Error.AccessDenied: Permission denied".into(),
        },
    );
    assert_eq!(
        model(&h).message.as_deref(),
        Some(logon::text::power_failed().as_str())
    );
}

#[test]
fn presses_beside_the_turn_off_dialog_do_nothing() {
    let (mut h, _d) = login(repriselogin::Interface::Classic);
    click_part(&mut h, Part::Power);
    assert_eq!(h.state.dialogs.views.len(), 1, "the Turn Off dialog");
    let parts = (h.state.greeter.login.as_ref().unwrap().view.layout.as_ref())
        .unwrap()
        .parts
        .clone();
    let (x, y) = (parts.iter())
        .map(|(_, r)| ((r.x + r.width / 2) as f64, (r.y + r.height / 2) as f64))
        .find(|&at| {
            !matches!(
                h.state.scene_hit(at.into()),
                crate::input::Hit::Dialog { .. }
            )
        })
        .expect("a part beside the dialog");
    let before = format!("{:?}", model(&h));
    h.click(x, y);
    assert_eq!(
        format!("{:?}", model(&h)),
        before,
        "the screen is untouched"
    );
    assert_eq!(h.state.dialogs.views.len(), 1, "only the Turn Off dialog");
}

#[test]
fn a_swipe_neither_opens_the_overview_nor_steps_desktops() {
    let (mut h, _d) = login(repriselogin::Interface::Classic);
    let desktop = h.state.desktops.current;
    h.swipe(3, &[(0.0, -60.0); 6]);
    assert!(h.state.overview.view.is_none(), "no overview");
    h.swipe(3, &[(-60.0, 0.0); 6]);
    assert_eq!(h.state.desktops.current, desktop, "the same desktop");
}

#[test]
fn the_lid_is_left_to_logind() {
    use smithay::backend::input::{Switch, SwitchState};
    let (mut h, _d) = login_with(repriselogin::Interface::Classic, Vec::new(), |c| {
        c.power.lid_close = crate::config::PowerAction::Ask;
    });
    crate::power::switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
    assert!(
        !h.state.power.lid_closed,
        "the greeter keeps no session lid state"
    );
    assert!(h.state.dialogs.views.is_empty(), "no Turn Off dialog");
}

#[test]
fn the_power_key_opens_turn_off() {
    let (mut h, _d) = login(repriselogin::Interface::Classic);
    tap(&mut h, &[POWER]);
    assert_eq!(h.state.dialogs.views.len(), 1, "the Turn Off dialog");
}

#[test]
fn space_on_a_focused_shut_down_opens_turn_off() {
    let (mut h, _d) = login(repriselogin::Interface::Classic);
    tap(&mut h, &[TAB, TAB, TAB, TAB, TAB]);
    assert_eq!(model(&h).focus, Part::Power);
    tap(&mut h, &[SPACE]);
    assert_eq!(h.state.dialogs.views.len(), 1, "the Turn Off dialog");
}

#[test]
fn switch_user_empties_the_classic_name_the_last_user_left() {
    let switched = |last_user: Option<&str>| Greeting {
        interface: repriselogin::Interface::Classic,
        show_users: true,
        users: vec![user("anna")],
        last_user: last_user.map(Into::into),
        recent_user: None,
        keyboard: Default::default(),
        notice: Some(Notice::SwitchUser),
        outputs: Vec::new(),
        background: None,
        animation: true,
        color_scheme: None,
        high_contrast: None,
    };
    let (mut h, mut d) = login(repriselogin::Interface::Classic);
    tap(&mut h, &[KEY_A, KEY_N, KEY_N, KEY_A, TAB, KEY_P]);
    d.says(&mut h, GreeterReply::Greeting(switched(None)));
    let m = model(&h);
    assert_eq!(
        (m.name.text(), m.password.text(), m.focus),
        ("", "", Part::Name),
        "the running screen"
    );
    setup(&mut h.state, switched(Some("anna")));
    let m = model(&h);
    assert_eq!((m.name.text(), m.focus), ("", Part::Name), "a new screen");
}

#[test]
fn glass_power_menu_restarts() {
    let (mut h, mut d) = login_with(repriselogin::Interface::Glass, vec![user("anna")], |_| {});
    click_part(&mut h, Part::PowerMenu);
    assert_eq!(h.state.menus.len(), 1, "the power menu");
    tap(&mut h, &[DOWN, ENTER]);
    assert_eq!(
        d.heard(),
        repriselogin::greeter::GreeterRequest::Power {
            action: PowerAction::Reboot
        }
    );
}

#[test]
fn caps_lock_shows_its_notice() {
    let (mut h, _d) = login(repriselogin::Interface::Classic);
    assert!(!model(&h).caps_lock);
    tap(&mut h, &[CAPSLOCK]);
    assert!(model(&h).caps_lock);
}

#[test]
fn a_held_backspace_repeats() {
    // The delay outlasts the test, so only the ticks driven here repeat.
    let (mut h, _d) = login_with(repriselogin::Interface::Classic, Vec::new(), |c| {
        c.keyboard.repeat_delay = 60_000;
    });
    tap(&mut h, &[KEY_A, KEY_N, KEY_N, KEY_A]);
    assert_eq!(model(&h).name.text(), "anna");
    h.key(BACKSPACE, true);
    assert_eq!(model(&h).name.text(), "ann", "the press");
    for left in ["an", "a", ""] {
        h.state.field_repeat_tick();
        assert_eq!(model(&h).name.text(), left);
    }
    h.key(BACKSPACE, false);
    assert!(
        h.state.key_input.field_repeat.is_none(),
        "the release ends it"
    );
}

#[test]
fn the_wheel_over_the_tiles_steps_through_them() {
    use smithay::backend::input::{Axis, AxisSource};
    let users = vec![user("anna"), user("bob"), user("carol")];
    let (mut h, _d) = login_with(repriselogin::Interface::Blue, users, |_| {});
    assert_eq!(model(&h).focus, Part::Tile(0));
    let r = (h.state.greeter.login.as_ref().unwrap().view.layout.as_ref())
        .and_then(|l| l.rect(Part::Tile(0)))
        .unwrap();
    h.pointer_to((r.x + 4) as f64, (r.y + 4) as f64);
    let down = AxisFrame::new(InputTime::now())
        .source(AxisSource::Wheel)
        .value(Axis::Vertical, 15.0)
        .v120(Axis::Vertical, 120);
    h.state.handle_axis(down);
    assert_eq!(model(&h).focus, Part::Tile(1));
}

#[test]
fn every_output_is_covered_and_only_the_first_has_the_screen() {
    let (mut h, _d) = login(repriselogin::Interface::Classic);
    h.output("TEST-2", 800, 600);
    let g = h.state.greeter.login.as_ref().unwrap();
    assert_eq!(g.view.covers.len(), 2);
    for c in &g.view.covers {
        assert_eq!(
            h.state.scene.parent(c.tree),
            Some(h.state.layers.background),
            "under any dialog"
        );
    }
    let screens: Vec<String> = (g.view.covers.iter())
        .filter(|c| c.screen.is_some())
        .map(|c| c.output.name())
        .collect();
    assert_eq!(screens, vec!["TEST-1".to_string()]);
    let first = (h.state.scene.outputs().iter())
        .find(|o| o.name() == "TEST-1")
        .cloned();
    assert_eq!(
        g.view.layout.as_ref().unwrap().output,
        h.state.layout_box(first.as_ref())
    );
}

#[test]
fn the_login_screen_has_no_taskbar_and_the_whole_output_to_itself() {
    let (mut h, _d) = login(repriselogin::Interface::Classic);
    h.output("TEST-2", 800, 600);
    assert!(h.state.bars.is_empty(), "no taskbar on any output");
    for o in h.state.scene.outputs().to_vec() {
        assert_eq!(h.state.usable_area(Some(&o)), h.state.layout_box(Some(&o)));
    }
}

/// `interface`'s greeter on one `w` x `h` output at `scale`, three users with pictures.
fn shown_at(interface: repriselogin::Interface, w: i32, h: i32, scale: f64) -> (Harness, Daemon) {
    use reprisekit::art::userpic;
    let users = vec![user("anna"), user("bob"), user("carol")];
    let (mut hn, d) = login_with(interface, users, |_| {});
    let o = hn.state.scene.outputs()[0].clone();
    o.change_current_state(
        Some(smithay::output::Mode {
            size: (w, h).into(),
            refresh: 60_000,
        }),
        None,
        Some(smithay::output::Scale::Fractional(scale)),
        None,
    );
    hn.state.update_layout();
    let g = hn.state.greeter.login.as_mut().unwrap();
    for (i, u) in g.view.model.users.iter_mut().enumerate() {
        u.picture = Some(userpic::draw(userpic::ALL[i], userpic::SAVED_PX));
    }
    redraw(&mut hn.state);
    (hn, d)
}

/// The first output as the scene shows it: the cover's backdrop, then the screen over it.
fn capture(h: &Harness) -> Canvas {
    let g = h.state.greeter.login.as_ref().unwrap();
    let o = g.view.covers[0].output.clone();
    let b = h.state.layout_box(Some(&o));
    let s = h.state.draw_scale_at(Some(&o));
    let theme = h.state.config.theme.scaled(s);
    let (w, hh) = ((b.width * s) as u32, (b.height * s) as u32);
    let mut out = match h.state.config.interface {
        Interface::Glass => {
            let b = reprisekit::interfaces::default_wallpaper(Interface::Glass).unwrap();
            let b = reprisekit::interfaces::resolve_wallpaper(b, &h.state.config.glass);
            reprisekit::wallpapers::render(b, w, hh, reprisekit::wallpapers::SEED)
        }
        _ => {
            let mut c = Canvas::new(w, hh);
            let [r, g, bl, _] = crate::logonview::backdrop(&h.state)
                .unwrap()
                .map(|v| (v * 255.0) as u8);
            c.fill_rect(c.bounds(), reprisekit::theme::Color::rgb(r, g, bl));
            c
        }
    };
    let (_, screen) =
        crate::logonview::screen(&mut g.view.model.clone(), &theme, &h.state.text, b, s);
    out.blit_canvas(0, 0, &screen);
    out
}

/// The screen of `h`, a greeter from [`shown_at`], on its password field with the change to it
/// played out.
fn on_password(h: &mut Harness, interface: repriselogin::Interface) {
    match interface {
        repriselogin::Interface::Classic => tap(h, &[KEY_A, KEY_N, KEY_N, KEY_A, ENTER]),
        repriselogin::Interface::Blue => tap(h, &[DOWN, ENTER]),
        repriselogin::Interface::Glass => {}
    }
    if view(h).play.is_some() {
        settle(h);
    }
    assert_eq!(model(h).focus, Part::Password, "{interface:?}");
}

#[test]
fn a_key_in_the_password_field_repaints_it_alone_and_leaves_the_screen_a_whole_redraw_draws() {
    for interface in [
        repriselogin::Interface::Classic,
        repriselogin::Interface::Blue,
        repriselogin::Interface::Glass,
    ] {
        for scale in [1, 2] {
            let (mut h, _d) = shown_at(interface, 1280 * scale, 800 * scale, scale as f64);
            h.output("TEST-2", 1024, 768);
            on_password(&mut h, interface);
            tap(&mut h, &[KEY_P]);
            for key in [
                KEY_W, KEY_4, BACKSPACE, KEY_2, BACKSPACE, BACKSPACE, BACKSPACE,
            ] {
                crate::backend::take_asks();
                crate::logonview::DRAW_PANICS.set(true);
                tap(&mut h, &[key]);
                crate::logonview::DRAW_PANICS.set(false);
                assert_eq!(
                    crate::backend::take_scene_outputs(),
                    ["TEST-1"],
                    "{interface:?} at {scale}: only the screen's output is asked"
                );
                assert!(
                    shown(&mut h).pixels == at_rest(&mut h).pixels,
                    "{interface:?} at {scale}: the screen after key {key} is a whole redraw's"
                );
            }
        }
    }
}

#[test]
fn caps_lock_and_a_message_repaint_their_notes_alone_and_leave_the_screen_a_whole_redraw_draws() {
    type Step = (&'static str, fn(&mut Harness));
    let steps: [Step; 6] = [
        ("caps on", |h| tap(h, &[CAPSLOCK])),
        ("message", |h| {
            view(h).model.info(logon::text::incorrect());
            update(&mut h.state);
        }),
        ("caps off", |h| tap(h, &[CAPSLOCK])),
        ("message cleared", |h| {
            view(h).model.message = None;
            update(&mut h.state);
        }),
        ("hint", |h| {
            view(h).model.hint = Some("Place a finger on the reader".into());
            update(&mut h.state);
        }),
        ("hint cleared", |h| {
            view(h).model.hint = None;
            update(&mut h.state);
        }),
    ];
    for interface in [
        repriselogin::Interface::Classic,
        repriselogin::Interface::Blue,
        repriselogin::Interface::Glass,
    ] {
        for scale in [1, 2] {
            let (mut h, _d) = shown_at(interface, 1280 * scale, 800 * scale, scale as f64);
            h.output("TEST-2", 1024, 768);
            on_password(&mut h, interface);
            tap(&mut h, &[KEY_P]);
            for (step, change) in steps {
                let before = shown(&mut h);
                crate::backend::take_asks();
                crate::logonview::DRAW_PANICS.set(true);
                change(&mut h);
                crate::logonview::DRAW_PANICS.set(false);
                // Glass shows Caps Lock in place of the message, so a message under it changes nothing.
                let changed = shown(&mut h).pixels != before.pixels;
                assert_eq!(
                    crate::backend::take_scene_outputs(),
                    if changed { &["TEST-1"][..] } else { &[] },
                    "{interface:?} at {scale}: {step} asks only the screen's output, if it changed"
                );
                assert!(
                    shown(&mut h).pixels == at_rest(&mut h).pixels,
                    "{interface:?} at {scale}: the screen after {step} is a whole redraw's"
                );
            }
        }
    }
}

/// `change` on the screen of `h` with a whole redraw refused: only the screen's output is asked for
/// a frame, and once what it began has played the screen is a whole redraw's.
fn in_part(h: &mut Harness, what: &str, change: impl FnOnce(&mut Harness)) {
    crate::backend::take_asks();
    crate::logonview::DRAW_PANICS.set(true);
    change(h);
    crate::logonview::DRAW_PANICS.set(false);
    let asked = crate::backend::take_scene_outputs();
    assert!(
        asked.iter().all(|o| o == "TEST-1"),
        "{what}: only the screen's output is asked, not {asked:?}"
    );
    if view(h).play.is_some() {
        settle(h);
    }
    assert!(
        shown(h).pixels == at_rest(h).pixels,
        "{what}: the screen is a whole redraw's"
    );
}

#[test]
fn a_failure_the_badge_and_classics_wrapped_heading_repaint_in_part() {
    for interface in [
        repriselogin::Interface::Classic,
        repriselogin::Interface::Blue,
        repriselogin::Interface::Glass,
    ] {
        for scale in [1, 2] {
            let at = format!("{interface:?} at {scale}");
            let (mut h, mut d) = shown_at(interface, 1280 * scale, 800 * scale, scale as f64);
            h.output("TEST-2", 1024, 768);
            on_password(&mut h, interface);
            tap(&mut h, &[KEY_P, KEY_W, ENTER]);
            let _ = d.heard();
            d.says(&mut h, secret("Password:"));
            assert_eq!(d.heard(), answered("pw"), "{at}");
            if view(&mut h).play.is_some() {
                settle(&mut h);
            }
            in_part(&mut h, &format!("{at}: failed"), |h| {
                d.says(
                    h,
                    GreeterReply::Error {
                        kind: ErrorKind::Auth,
                        text: "Authentication failure".into(),
                    },
                );
                assert_eq!(
                    view(h).play.is_some(),
                    interface != repriselogin::Interface::Classic,
                    "the failure plays on Blue and Glass"
                );
            });
            if interface != repriselogin::Interface::Classic {
                view(&mut h).model.set_busy(true);
                view(&mut h).model.take_motion();
                redraw(&mut h.state);
                view(&mut h).model.fail(logon::text::incorrect());
                logonview::update(&mut h.state, &HOST);
                next_frame(&mut h, Some(16));
                let what = format!("{at}: typed into and failed again while the failure plays");
                in_part(&mut h, &what, |h| {
                    logonview::type_text(&mut h.state, &HOST, "x");
                    tap(h, &[CAPSLOCK]);
                    assert!(view(h).play.is_some(), "the failure plays on");
                    next_frame(h, Some(48));
                    view(h).model.fail(logon::text::incorrect());
                    logonview::update(&mut h.state, &HOST);
                    assert!(view(h).play.is_some(), "the second failure plays");
                });
                tap(&mut h, &[CAPSLOCK]);
            }
            h.state.config.effects.logon_animation = false;
            view(&mut h).model.set_busy(true);
            redraw(&mut h.state);
            in_part(&mut h, &format!("{at}: failed, nothing playing"), |h| {
                logonview::UPLOADS.set((0, 0, 0));
                view(h).model.fail(logon::text::incorrect());
                logonview::update(&mut h.state, &HOST);
                assert!(view(h).play.is_none(), "nothing plays");
                let (rects, ..) = logonview::UPLOADS.get();
                assert!(
                    rects > 1,
                    "the rects repainted are shown apart, not {rects}"
                );
            });
            h.state.config.effects.logon_animation = true;
            for (step, layout) in [("badge shown", "us,hu"), ("badge gone", "us")] {
                in_part(&mut h, &format!("{at}: {step}"), |h| {
                    h.state.config.keyboard.layout = layout.into();
                    h.state.layouts_configured();
                    assert_eq!(model(h).layout.is_some(), layout == "us,hu", "{step}");
                });
            }
            view(&mut h).model.admin(logon::PowerAction::PowerOff);
            redraw(&mut h.state);
            if view(&mut h).play.is_some() {
                settle(&mut h);
            }
            for step in ["caps on", "caps off"] {
                in_part(
                    &mut h,
                    &format!("{at}: {step} on the administrator's form"),
                    |h| tap(h, &[CAPSLOCK]),
                );
            }
        }
    }
}

#[test]
fn hover_a_click_and_the_wheel_repaint_in_part() {
    use smithay::backend::input::{Axis, AxisSource};
    let centre = |h: &mut Harness, part: Part| {
        let r = (view(h).layout.as_ref())
            .and_then(|l| l.rect(part))
            .unwrap_or_else(|| panic!("{part:?} is laid out"));
        ((r.x + r.width / 2) as f64, (r.y + r.height / 2) as f64)
    };
    let mut stepped = false;
    for interface in [
        repriselogin::Interface::Classic,
        repriselogin::Interface::Blue,
        repriselogin::Interface::Glass,
    ] {
        for scale in [1, 2] {
            let at = format!("{interface:?} at {scale}");
            let (mut h, _d) = shown_at(interface, 1280 * scale, 800 * scale, scale as f64);
            h.output("TEST-2", 1024, 768);
            if matches!(model(&h).focus, Part::Tile(_)) {
                let (x, y) = centre(&mut h, Part::Tile(0));
                h.pointer_to(x, y);
                if view(&mut h).play.is_some() {
                    settle(&mut h);
                }
                in_part(&mut h, &format!("{at}: the wheel over the tiles"), |h| {
                    let down = AxisFrame::new(InputTime::now())
                        .source(AxisSource::Wheel)
                        .value(Axis::Vertical, 15.0)
                        .v120(Axis::Vertical, 120);
                    h.state.handle_axis(down);
                    assert!(model(h).focus != Part::Tile(0), "the next tile");
                });
            }
            stepped |= matches!(model(&h).focus, Part::Tile(_));
            on_password(&mut h, interface);
            let (x, y) = centre(&mut h, Part::Submit);
            in_part(&mut h, &format!("{at}: hover on the submit button"), |h| {
                h.pointer_to(x, y);
                assert!(model(h).lit.is_some(), "the button lights");
            });
            in_part(&mut h, &format!("{at}: hover off it"), |h| {
                h.pointer_to(1.0, 1.0);
                assert!(model(h).lit.is_none(), "nothing lit");
            });
            let field = match interface {
                repriselogin::Interface::Classic => Part::Name,
                _ => Part::Password,
            };
            let (x, y) = centre(&mut h, field);
            in_part(&mut h, &format!("{at}: a click on {field:?}"), |h| {
                h.click(x, y);
                assert_eq!(model(h).focus, field);
            });
        }
    }
    assert!(stepped, "some interface's list took the wheel");
}

#[test]
fn glass_tiles_picked_and_left_with_keys_typed_through_repaint_in_part() {
    let flies = |h: &mut Harness| {
        view(h)
            .play
            .as_ref()
            .is_some_and(|p| p.t.carried_at(0).is_some())
    };
    for scale in [1, 2] {
        let at = format!("Glass at {scale}");
        let interface = repriselogin::Interface::Glass;
        let (mut h, _d) = shown_at(interface, 1280 * scale, 800 * scale, scale as f64);
        h.output("TEST-2", 1024, 768);
        on_password(&mut h, interface);
        in_part(&mut h, &format!("{at}: back to the list"), |h| {
            tap(h, &[ESC]);
            assert!(flies(h), "the frame flies back");
            next_frame(h, Some(40));
            tap(h, &[CAPSLOCK]);
        });
        in_part(
            &mut h,
            &format!("{at}: a tile opened with keys typed"),
            |h| {
                tap(h, &[ENTER]);
                assert!(flies(h), "the frame flies to its place");
                next_frame(h, Some(40));
                tap(h, &[KEY_P, KEY_W, CAPSLOCK]);
                next_frame(h, Some(120));
            },
        );
        in_part(
            &mut h,
            &format!("{at}: back mid-pick, opened mid-back"),
            |h| {
                tap(h, &[ESC]);
                assert!(flies(h), "the frame flies back from where it is");
                next_frame(h, Some(60));
                tap(h, &[ENTER]);
                assert!(flies(h), "the frame flies on");
                next_frame(h, Some(30));
                tap(h, &[KEY_W]);
            },
        );
        assert!(
            model(&h).password.text().ends_with('w'),
            "{at}: the key typed mid-pick"
        );
    }
}

/// Prints what a change costs each greeter at 1920x1080 and at 3840x2160 at scale 2, with a
/// second output beside it: a key typed into the password field, Shift tapped (the input path a
/// Caps Lock tap takes, drawing nothing), Caps Lock toggled, a message set and cleared, the layout
/// badge shown and taken away, Caps Lock toggled on the administrator's form, and a failed login
/// with the screen's changes playing and with them off, each also through a whole redraw (the
/// frames that play timed apart), a key typed while the failure plays, and on Blue and Glass back
/// to the list and a tile opened. Per change: the thread's CPU time, the device px it changes, the device px
/// the scene compared and damaged for the screen shown in part, and the outputs it asks for a
/// frame; and the time of a whole redraw. Run with `--ignored --nocapture`.
#[test]
#[ignore = "timing tool, run by hand"]
fn typing_cost() {
    const N: u32 = 40;
    /// The CPU time this thread has used, which a busy machine inflates less than the wall clock.
    fn cpu() -> std::time::Duration {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `t` is a valid timespec for the call to fill.
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
        std::time::Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }
    fn cost(h: &mut Harness, change: impl FnMut(&mut Harness, u32)) -> String {
        staged(h, |_| {}, change)
    }
    /// [`cost`] of `change` after `prepare`, which is not timed.
    fn staged(
        h: &mut Harness,
        mut prepare: impl FnMut(&mut Harness),
        mut change: impl FnMut(&mut Harness, u32),
    ) -> String {
        let (mut spent, mut changed, mut asked) = (std::time::Duration::ZERO, 0, 0);
        let (mut compared, mut damaged) = (0, 0);
        for i in 0..N {
            prepare(h);
            let before = shown(h);
            crate::backend::take_asks();
            logonview::UPLOADS.set((0, 0, 0));
            let t = cpu();
            change(h, i);
            spent += cpu() - t;
            let (_, cmp, dmg) = logonview::UPLOADS.get();
            (compared, damaged) = (compared + cmp, damaged + dmg);
            asked += crate::backend::take_scene_outputs().len();
            let r = before.differing_rect(&shown(h));
            changed += r.width as u64 * r.height as u64;
        }
        let n = u64::from(N);
        format!(
            "{:?}, {} device px, uploaded in part: {} compared, {} damaged, {:.1} outputs",
            spent / N,
            changed / n,
            compared / n,
            damaged / n,
            asked as f64 / f64::from(N),
        )
    }
    /// The frames of what plays, one each 16 ms, timed.
    fn play_out(h: &mut Harness) -> std::time::Duration {
        let t = cpu();
        if view(h).play.is_some() {
            let ms = play_ms(h);
            for at in (0..=ms + 16).step_by(16) {
                next_frame(h, Some(at));
            }
        }
        cpu() - t
    }
    /// A failed login from a check in progress, the busy screen drawn untimed, then shown by
    /// `show`; the frames of what then plays, one each 16 ms, are timed apart.
    fn failed(h: &mut Harness, show: fn(&mut State, &logonview::Host)) -> String {
        let mut played = std::time::Duration::ZERO;
        let out = staged(
            h,
            |h| {
                played += play_out(h);
                view(h).model.set_busy(true);
                view(h).model.take_motion();
                redraw(&mut h.state);
            },
            |h, _| {
                view(h).model.fail(logon::text::incorrect());
                show(&mut h.state, &HOST);
            },
        );
        played += play_out(h);
        format!("{out}; frames after it {:?}", played / N)
    }
    /// Back to the list (Escape) from a tile, and a tile opened (Enter) from the list, each from a
    /// screen at rest; the frames of what then plays timed apart.
    fn flights(h: &mut Harness) -> [String; 2] {
        [ESC, ENTER].map(|key| {
            let mut played = std::time::Duration::ZERO;
            let out = staged(
                h,
                |h| {
                    played += play_out(h);
                    loop {
                        let to = match model(h).screen {
                            logon::Screen::Message => ENTER,
                            logon::Screen::Tiles if key == ESC => ENTER,
                            logon::Screen::Tile(_) if key == ENTER => ESC,
                            _ => break,
                        };
                        tap(h, &[to]);
                        play_out(h);
                    }
                },
                |h, _| tap(h, &[key]),
            );
            played += play_out(h);
            format!("{out}; frames after it {:?}", played / N)
        })
    }
    /// A key typed 16 ms into a failure as it plays, the failure begun untimed.
    fn typed_while_failing(h: &mut Harness) -> String {
        let out = staged(
            h,
            |h| {
                if view(h).play.is_some() {
                    settle(h);
                }
                view(h).model.set_busy(true);
                view(h).model.take_motion();
                redraw(&mut h.state);
                view(h).model.fail(logon::text::incorrect());
                logonview::update(&mut h.state, &HOST);
                next_frame(h, Some(16));
            },
            |h, _| logonview::type_text(&mut h.state, &HOST, "p"),
        );
        if view(h).play.is_some() {
            settle(h);
        }
        out
    }
    let two = || {
        ["EN", "HU"]
            .map(|short| reprisefs::xkb::Described {
                short: short.into(),
                description: short.into(),
            })
            .to_vec()
    };
    for interface in [
        repriselogin::Interface::Classic,
        repriselogin::Interface::Blue,
        repriselogin::Interface::Glass,
    ] {
        for (w, hh, scale) in [(1920, 1080, 1.0), (3840, 2160, 2.0)] {
            let (mut h, _d) = shown_at(interface, w, hh, scale);
            h.output("TEST-2", 1024, 768);
            on_password(&mut h, interface);
            tap(&mut h, &[KEY_P, KEY_W]);
            let whole = cost(&mut h, |h, _| redraw(&mut h.state));
            let key = cost(&mut h, |h, i| match i % 2 {
                0 => logonview::type_text(&mut h.state, &HOST, "p"),
                _ => logonview::repeat_backspace(&mut h.state, &HOST),
            });
            let shift = cost(&mut h, |h, _| tap(h, &[LEFTSHIFT]));
            let caps = cost(&mut h, |h, _| tap(h, &[CAPSLOCK]));
            let message = cost(&mut h, |h, i| {
                match i % 2 {
                    0 => view(h)
                        .model
                        .info("The login service did not answer.".into()),
                    _ => view(h).model.message = None,
                }
                logonview::update(&mut h.state, &HOST);
            });
            let badge = cost(&mut h, |h, i| {
                h.state.key_input.layouts.labels = if i % 2 == 0 { two() } else { Vec::new() };
                logonview::update(&mut h.state, &HOST);
            });
            let fail = failed(&mut h, logonview::update);
            let fail_whole = failed(&mut h, logonview::redraw);
            let fail_typed = typed_while_failing(&mut h);
            let [back, pick] = match interface {
                repriselogin::Interface::Classic => Default::default(),
                _ => flights(&mut h),
            };
            h.state.config.effects.logon_animation = false;
            let fail_still = failed(&mut h, logonview::update);
            let fail_still_whole = failed(&mut h, logonview::redraw);
            view(&mut h).model.set_busy(false);
            view(&mut h).model.admin(logon::PowerAction::PowerOff);
            redraw(&mut h.state);
            let admin_caps = cost(&mut h, |h, _| tap(h, &[CAPSLOCK]));
            eprintln!(
                "{interface:?} {w}x{hh} at scale {scale}:\n  whole redraw {whole}\n  key {key}\n  shift {shift}\n  \
                 caps lock {caps}\n  message {message}\n  badge on/off {badge}\n  failed login {fail}\n  \
                 failed login drawn whole {fail_whole}\n  key typed while it plays {fail_typed}\n  failed login, nothing playing {fail_still}\n  \
                 failed login, nothing playing, drawn whole {fail_still_whole}\n  \
                 back to the list {back}\n  tile opened {pick}\n  \
                 caps lock on the administrator's form {admin_caps}"
            );
        }
    }
}

/// Renders each greeter at rest and after a wrong password, at scales 1 and 2, to
/// `target/greeter-preview/` and prints a redraw's cost. Run with `--ignored --nocapture`.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_greeter_preview() {
    let dir = reprisekit::crate_dir!().join("target/greeter-preview");
    std::fs::create_dir_all(&dir).unwrap();
    for (interface, name) in [
        (repriselogin::Interface::Classic, "classic"),
        (repriselogin::Interface::Blue, "blue"),
        (repriselogin::Interface::Glass, "glass"),
    ] {
        for scale in [1, 2] {
            let (mut h, mut d) = shown_at(interface, 1280 * scale, 800 * scale, scale as f64);
            if interface == repriselogin::Interface::Blue {
                tap(&mut h, &[DOWN, ENTER]);
            }
            if interface == repriselogin::Interface::Classic {
                tap(&mut h, &[KEY_A, KEY_N, KEY_N, KEY_A, ENTER]);
            }
            tap(&mut h, &[KEY_P, KEY_W]);
            let write = |h: &Harness, state: &str| {
                let path = dir.join(format!("{name}-{state}@{scale}.png"));
                std::fs::write(&path, reprisekit::raster::to_png(&capture(h))).unwrap();
                eprintln!("wrote {}", path.display());
            };
            write(&h, "typed");
            tap(&mut h, &[ENTER]);
            let _ = d.heard();
            d.says(
                &mut h,
                GreeterReply::Error {
                    kind: ErrorKind::Auth,
                    text: String::new(),
                },
            );
            write(&h, "incorrect");
        }
        let (mut h, _d) = shown_at(interface, 3840, 2160, 2.0);
        const N: u32 = 20;
        let t = std::time::Instant::now();
        for _ in 0..N {
            redraw(&mut h.state);
        }
        let full = t.elapsed() / N;
        let g = h.state.greeter.login.as_ref().unwrap();
        let o = g.view.covers[0].output.clone();
        let b = h.state.layout_box(Some(&o));
        let theme = h.state.config.theme.scaled(2);
        let mut m = g.view.model.clone();
        let paint = |m: &mut Logon| {
            let t = std::time::Instant::now();
            for _ in 0..N {
                crate::logonview::screen(m, &theme, &h.state.text, b, 2);
            }
            t.elapsed() / N
        };
        let painting = paint(&mut m);
        for u in &mut m.users {
            u.picture = None;
        }
        eprintln!(
            "{name} 3840x2160 at scale 2: redraw {full:?}, of it painting {painting:?}, \
             {:?} without pictures",
            paint(&mut m)
        );
    }
}

#[test]
fn the_screen_goes_on_the_greetings_primary_output_while_it_is_connected() {
    let primary = |name: &str| crate::config::OutputConfig {
        name: name.into(),
        scale: Some(1.0),
        mode: None,
        adaptive_sync: None,
        transform: crate::config::Transform::Normal,
        position: None,
        primary: true,
        icc_profile: None,
    };
    for (named, on) in [("TEST-2", "TEST-2"), ("HDMI-A-9", "TEST-1")] {
        let (mut h, _d) = login_with(repriselogin::Interface::Classic, Vec::new(), |c| {
            c.outputs = vec![primary(named)]
        });
        h.output("TEST-2", 800, 600);
        let g = h.state.greeter.login.as_ref().unwrap();
        let screens: Vec<String> = (g.view.covers.iter())
            .filter(|c| c.screen.is_some())
            .map(|c| c.output.name())
            .collect();
        assert_eq!(screens, [on], "{named} primary");
        let o = (h.state.scene.outputs().iter()).find(|o| o.name() == on);
        assert_eq!(
            g.view.layout.as_ref().unwrap().output,
            h.state.layout_box(o),
            "{named} primary"
        );
    }
}

#[test]
fn a_background_that_does_not_load_gives_back_the_interfaces_own_look() {
    let junk = crate::harness::scratch().join("not-a-picture.png");
    std::fs::write(&junk, b"not a picture").unwrap();
    for interface in [
        repriselogin::Interface::Classic,
        repriselogin::Interface::Glass,
    ] {
        let greeting = Greeting {
            interface,
            show_users: true,
            users: Vec::new(),
            last_user: None,
            recent_user: None,
            keyboard: Default::default(),
            notice: None,
            outputs: Vec::new(),
            background: Some(repriselogin::machine::Background::Picture),
            animation: true,
            color_scheme: None,
            high_contrast: None,
        };
        let mut config = crate::greeter::config_from(&greeting);
        config.wallpaper.image = Some(junk.clone());
        let mut h = Harness::with_host(config, Host::Greeter);
        h.output("TEST-1", 1024, 768);
        setup(&mut h.state, greeting);
        h.state.apply_wallpaper_config();
        for _ in 0..100 {
            if !model(&h).over_picture {
                break;
            }
            h.run_for(20);
        }
        assert!(!model(&h).over_picture, "{interface:?}");
        let default = crate::greeter::default_wallpaper(crate::greeter::interface(interface));
        assert_eq!(h.state.config.wallpaper.image, default, "{interface:?}");
        let g = h.state.greeter.login.as_ref().unwrap();
        let rect = g.view.covers[0].rect;
        assert_eq!(
            h.state.scene.enabled(rect),
            interface == repriselogin::Interface::Classic,
            "Classic's desktop colour is back; Glass lies over its wallpaper"
        );
    }
}

/// A Glass greeter on its two users' tiles, at rest; `tune` adjusts the config.
fn glass_tiles(tune: impl FnOnce(&mut crate::config::Config)) -> (Harness, Daemon) {
    let users = vec![user("anna"), user("bob")];
    let (mut h, d) = login_with(repriselogin::Interface::Glass, users, tune);
    click_part(&mut h, Part::SwitchUser);
    if view(&mut h).play.is_some() {
        settle(&mut h);
    }
    assert_eq!(model(&h).screen, logon::Screen::Tiles);
    (h, d)
}

fn view(h: &mut Harness) -> &mut crate::logonview::LogonView {
    &mut h
        .state
        .greeter
        .login
        .as_mut()
        .expect("the login screen")
        .view
}

/// The asks made by the frame about to render on the screen's output, what plays on it begun
/// `ago` ms before when given.
fn next_frame(h: &mut Harness, ago: Option<u64>) -> Vec<String> {
    if let (Some(ms), Some(p)) = (ago, view(h).play.as_mut()) {
        p.since = Some(crate::logonview::now() - std::time::Duration::from_millis(ms));
    }
    let o = h.state.scene.outputs()[0].clone();
    crate::backend::take_asks();
    crate::backend::advance(&mut h.state, &o);
    let asks = crate::backend::take_asks();
    asks.into_iter().map(|(o, _)| o).collect()
}

/// Ms the change playing takes.
fn play_ms(h: &mut Harness) -> u64 {
    u64::from(view(h).play.as_ref().expect("a change plays").t.ms())
}

/// Let the change playing run to its end.
fn settle(h: &mut Harness) {
    let ms = play_ms(h);
    next_frame(h, Some(ms + 1));
}

/// The screen at rest as its model draws it whole.
fn at_rest(h: &mut Harness) -> Canvas {
    let o = h.state.scene.outputs()[0].clone();
    let b = h.state.layout_box(Some(&o));
    let s = h.state.draw_scale_at(Some(&o));
    let theme = h.state.config.theme.scaled(s);
    let mut m = model(h).clone();
    crate::logonview::screen(&mut m, &theme, &h.state.text, b, s).1
}

fn shown(h: &mut Harness) -> Canvas {
    view(h).shown.clone().expect("the screen was drawn")
}

#[test]
fn a_settled_transition_asks_no_more_frames() {
    let (mut h, _d) = glass_tiles(|_| {});
    click_part(&mut h, Part::Tile(0));
    let p = view(&mut h).play.as_ref().expect("the pick plays");
    assert_eq!(p.t.change, logon::Change::Pick(Part::Tile(0)));
    assert!(p.since.is_none(), "the clock waits for the first frame");
    assert_eq!(next_frame(&mut h, None), ["TEST-1"]);
    assert!(view(&mut h).play.as_ref().unwrap().since.is_some());
    assert_eq!(next_frame(&mut h, Some(100)), ["TEST-1"], "mid-pick asks");
    assert!(
        shown(&mut h) != at_rest(&mut h),
        "mid-pick is between the screens"
    );
    let ms = play_ms(&mut h);
    next_frame(&mut h, Some(ms + 1));
    assert!(view(&mut h).play.is_none(), "the pick ended");
    assert!(
        shown(&mut h) == at_rest(&mut h),
        "the end is the screen at rest"
    );
    assert_eq!(next_frame(&mut h, None), Vec::<String>::new());
}

#[test]
fn the_ring_turns_while_busy_and_asks_nothing_once_the_failure_settles() {
    let (mut h, mut d) = glass_tiles(|_| {});
    click_part(&mut h, Part::Tile(0));
    settle(&mut h);
    tap(&mut h, &[KEY_P, KEY_W, ENTER]);
    assert_eq!(
        d.heard(),
        repriselogin::greeter::GreeterRequest::CreateSession {
            user: "anna".into()
        }
    );
    assert!(model(&h).busy);
    assert_eq!(
        view(&mut h).play.as_ref().map(|p| p.t.change),
        Some(logon::Change::Busy)
    );
    settle(&mut h);
    assert_eq!(
        next_frame(&mut h, None),
        ["TEST-1"],
        "the ring asks for its next step"
    );
    assert_eq!(model(&h).spin, 0, "the ring starts from step 0");
    crate::logonview::pass(70);
    assert_eq!(next_frame(&mut h, None), ["TEST-1"]);
    assert!(
        model(&h).spin >= 3,
        "the ring turned, at step {}",
        model(&h).spin
    );
    assert!(
        shown(&mut h).pixels == at_rest(&mut h).pixels,
        "the turned ring is the one drawn whole"
    );
    d.says(
        &mut h,
        GreeterReply::Error {
            kind: ErrorKind::Auth,
            text: "Authentication failure".into(),
        },
    );
    assert!(!model(&h).busy);
    assert_eq!(
        view(&mut h).play.as_ref().map(|p| p.t.change),
        Some(logon::Change::Fail)
    );
    settle(&mut h);
    assert_eq!(next_frame(&mut h, None), Vec::<String>::new());
    assert_eq!(model(&h).spin, 0);
}

#[test]
fn the_ring_draws_and_asks_for_frames_only_on_its_steps() {
    let (mut h, mut d) = glass_tiles(|_| {});
    click_part(&mut h, Part::Tile(0));
    settle(&mut h);
    tap(&mut h, &[KEY_P, KEY_W, ENTER]);
    let _ = d.heard();
    settle(&mut h);
    let ms = std::time::Duration::from_millis;
    let since = crate::logonview::now() - ms(25);
    view(&mut h).ring = Some(since);
    crate::backend::take_steps();
    next_frame(&mut h, None);
    assert_eq!(model(&h).spin, 1);
    assert_eq!(
        crate::backend::take_steps(),
        [since + ms(40)],
        "the next step's frame"
    );
    let drawn = shown(&mut h);
    next_frame(&mut h, None);
    assert_eq!(
        crate::backend::take_steps(),
        [since + ms(40)],
        "a frame between steps asks for the step again"
    );
    assert!(shown(&mut h) == drawn, "and draws nothing");
}

#[test]
fn keys_typed_during_a_pick_reach_the_password_box() {
    let (mut h, _d) = glass_tiles(|_| {});
    click_part(&mut h, Part::Tile(0));
    next_frame(&mut h, Some(30));
    tap(&mut h, &[KEY_A, KEY_A, KEY_A]);
    assert_eq!(model(&h).password.text(), "aaa");
    assert!(view(&mut h).play.is_some(), "the pick still plays");
    settle(&mut h);
    let rest = at_rest(&mut h);
    assert!(shown(&mut h) == rest, "three bullets in the box at rest");
}

#[test]
fn a_click_mid_pick_lands_on_the_screen_it_goes_to() {
    let (mut h, _d) = glass_tiles(|_| {});
    click_part(&mut h, Part::Tile(0));
    next_frame(&mut h, Some(120));
    let p = view(&mut h).play.as_ref().unwrap();
    let (from, to) = (p.t.carried_at(0), p.t.carried_at(p.t.ms()));
    click_part(&mut h, Part::SwitchUser);
    assert_eq!(model(&h).screen, logon::Screen::Tiles);
    let p = view(&mut h).play.as_ref().expect("the way back plays");
    assert_eq!(p.t.change, logon::Change::Back(Part::Tile(0)));
    let start = p.t.carried_at(0);
    assert!(
        start != from && start != to,
        "the frame flies back from where it was: {start:?}, not {from:?} or {to:?}"
    );
}

#[test]
fn with_logon_animation_off_nothing_plays() {
    let (mut h, _d) = glass_tiles(|c| c.effects.logon_animation = false);
    click_part(&mut h, Part::Tile(0));
    assert_eq!(model(&h).screen, logon::Screen::Tile(0));
    assert!(view(&mut h).play.is_none());
    assert_eq!(next_frame(&mut h, None), Vec::<String>::new());
    assert!(shown(&mut h) == at_rest(&mut h));
}

#[test]
fn a_right_password_says_welcome_while_the_session_starts() {
    let (mut h, mut d) = logged_in();
    assert_eq!(model(&h).said(), Some(logon::text::verifying()));
    d.says(&mut h, GreeterReply::Success);
    assert_eq!(
        d.heard(),
        repriselogin::greeter::GreeterRequest::StartSession
    );
    assert_eq!(model(&h).said(), Some(logon::text::welcome()));
}

/// A Glass greeting for anna and bob, anna's tile noted `anna`.
fn glass_greeting(anna: Option<Note>, notice: Option<Notice>) -> Greeting {
    let mut users = vec![user("anna"), user("bob")];
    users[0].note = anna;
    Greeting {
        interface: repriselogin::Interface::Glass,
        show_users: true,
        users,
        last_user: Some("anna".into()),
        recent_user: None,
        keyboard: Default::default(),
        notice,
        outputs: Vec::new(),
        background: None,
        animation: true,
        color_scheme: None,
        high_contrast: None,
    }
}

#[test]
fn a_greeter_started_by_switch_user_brings_its_tiles_in() {
    let (mut h, _d) = login_with(repriselogin::Interface::Glass, Vec::new(), |_| {});
    setup(
        &mut h.state,
        glass_greeting(Some(Note::Locked), Some(Notice::SwitchUser)),
    );
    assert_eq!(model(&h).screen, logon::Screen::Tiles);
    let p = view(&mut h).play.as_ref().expect("the tiles come in");
    assert_eq!(p.t.change, logon::Change::Enter);
    assert!(p.since.is_none(), "the clock waits for the first frame");
    assert_eq!(next_frame(&mut h, None), ["TEST-1"]);
    settle(&mut h);
    assert!(shown(&mut h) == at_rest(&mut h));
}

#[test]
fn a_greeting_that_changes_a_tiles_note_shows_it_in_place() {
    let (mut h, mut d) = glass_tiles(|_| {});
    click_part(&mut h, Part::Tile(0));
    settle(&mut h);
    tap(&mut h, &[KEY_A, KEY_A, KEY_A]);
    d.says(
        &mut h,
        GreeterReply::Greeting(glass_greeting(Some(Note::Locked), None)),
    );
    assert_eq!(model(&h).users[0].note, Some(UserNote::Locked));
    assert!(view(&mut h).play.is_none(), "nothing plays");
    assert_eq!(model(&h).password.text(), "aaa", "the typed password stays");
    assert!(shown(&mut h) == at_rest(&mut h), "the note shows at once");
    assert_eq!(next_frame(&mut h, None), Vec::<String>::new());
}

#[test]
fn the_screen_enters_when_the_seat_comes_back_and_its_clock_waits_for_the_first_frame() {
    let (mut h, _d) = glass_tiles(|_| {});
    came_forward(&mut h.state);
    let p = view(&mut h).play.as_ref().expect("the screen enters");
    assert_eq!(p.t.change, logon::Change::Enter);
    assert!(p.since.is_none());
    assert_eq!(next_frame(&mut h, None), ["TEST-1"]);
    assert!(view(&mut h).play.as_ref().unwrap().since.is_some());
}

#[test]
fn a_fresh_greeters_tiles_enter_once_the_session_fade_begins_to_show_them() {
    let (mut h, _d) = login_with(repriselogin::Interface::Glass, Vec::new(), |_| {});
    h.state.session_fade = crate::sessionfade::SessionFade::new(600);
    setup(
        &mut h.state,
        glass_greeting(Some(Note::Locked), Some(Notice::SwitchUser)),
    );
    let o = h.state.scene.outputs()[0].clone();
    let ms = std::time::Duration::from_millis;
    let armed = std::time::Instant::now() - ms(2000);
    let since = |h: &mut Harness| view(h).play.as_ref().expect("the tiles come in").since;
    next_frame(&mut h, None);
    assert!(
        since(&mut h).is_none(),
        "the first frame is under the black"
    );
    let fade = h.state.session_fade.fade_mut();
    fade.frame(&o, true, armed);
    fade.modeset(&o, armed);
    fade.presented(&o, armed + ms(37));
    next_frame(&mut h, None);
    assert!(
        since(&mut h).is_none(),
        "the clock waits through the black after the modeset"
    );
    h.state
        .session_fade
        .fade_mut()
        .presented(&o, armed + ms(1038));
    assert_eq!(next_frame(&mut h, None), ["TEST-1"]);
    assert!(since(&mut h).is_some(), "the clock starts with the fade in");
    assert!(
        shown(&mut h) != at_rest(&mut h),
        "the tiles are still on their way in"
    );
}

#[test]
fn a_scale_change_mid_enter_carries_the_enter_on_from_where_it_was() {
    let (mut h, _d) = glass_tiles(|_| {});
    came_forward(&mut h.state);
    next_frame(&mut h, Some(0));
    let since = view(&mut h).play.as_ref().unwrap().since;
    let o = h.state.scene.outputs()[0].clone();
    o.change_current_state(
        None,
        None,
        Some(smithay::output::Scale::Fractional(2.0)),
        None,
    );
    h.state.update_layout();
    let p = view(&mut h).play.as_ref().expect("the Enter carries on");
    assert_eq!(p.t.change, logon::Change::Enter);
    assert_eq!(p.since, since, "it carries on from where it was");
    let l = view(&mut h).layout.as_ref().unwrap().output;
    assert_eq!((l.width, l.height), (512, 384), "laid out at scale 2");
    assert!(
        shown(&mut h) != at_rest(&mut h),
        "the tiles are still on their way in"
    );
    assert_eq!(next_frame(&mut h, None), ["TEST-1"]);
    settle(&mut h);
    assert!(shown(&mut h) == at_rest(&mut h), "it ends at rest");
}

#[test]
fn a_user_picture_over_256_px_a_side_is_kept_at_256_square_and_a_small_one_as_it_is() {
    let dir = std::env::temp_dir().join(format!("reprise-greeter-picture-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut users = vec![];
    for (name, w, h) in [("ann", 600, 300), ("bob", 100, 100), ("cy", 600, 100)] {
        let path = dir.join(name);
        std::fs::write(&path, reprisekit::raster::to_png(&Canvas::new(w, h))).unwrap();
        users.push(repriselogin::greeter::UserEntry {
            picture: Some(path),
            ..user(name)
        });
    }
    let (h, _d) = login_with(repriselogin::Interface::Glass, users, |_| {});
    let _ = std::fs::remove_dir_all(&dir);
    let side = |i: usize| {
        let p = model(&h).users[i]
            .picture
            .as_ref()
            .expect("the picture loads");
        (p.width, p.height)
    };
    assert_eq!(side(0), (256, 256));
    assert_eq!(side(1), (100, 100));
    assert_eq!(side(2), (256, 256), "the short side grows to 256");
}

#[test]
fn the_login_screen_repaints_in_part_for_its_target_and_whole_for_a_new_one() {
    use reprisekit::raster::{Order, Subpixel};
    let (mut h, _d) = login(repriselogin::Interface::Classic);
    let out = h.state.first_output().expect("the output");
    crate::output::set_panel_order(&out, Order::Rgb);
    h.state.config.effects.logon_animation = false;
    redraw(&mut h.state);
    let typed = |h: &mut Harness| {
        crate::logonview::UPLOADS.set((0, 0, 0));
        crate::logonview::type_text(&mut h.state, &HOST, "x");
        crate::logonview::UPLOADS.get().0
    };
    assert!(typed(&mut h) > 0, "the same target repaints in part");
    h.state.config.subpixel = Subpixel::Auto;
    assert_eq!(typed(&mut h), 0, "a new target draws the screen whole");
    assert!(typed(&mut h) > 0, "and in part again after");
}

const KEY_H: u32 = 35;

fn super_alt_h(h: &mut Harness) {
    for k in [LEFTMETA, LEFTALT, KEY_H] {
        h.key(k, true);
    }
    for k in [KEY_H, LEFTALT, LEFTMETA] {
        h.key(k, false);
    }
}

/// Answer the High Contrast question, which asks `asks`, with Enter (Yes).
fn high_contrast_yes(h: &mut Harness, asks: &str) {
    let top = (h.state.dialogs.views.last()).expect("the High Contrast question");
    assert_eq!(top.dialog.title, "High Contrast");
    assert!(top.dialog.text.contains(asks), "{}", top.dialog.text);
    h.key(ENTER, true);
    h.key(ENTER, false);
    assert!(h.state.dialogs.views.is_empty(), "Yes closes the question");
}

fn greeting_in(interface: repriselogin::Interface, high_contrast: Option<bool>) -> Greeting {
    Greeting {
        interface,
        show_users: true,
        users: vec![user("anna")],
        last_user: None,
        recent_user: None,
        keyboard: Default::default(),
        notice: None,
        outputs: Vec::new(),
        background: None,
        animation: true,
        color_scheme: None,
        high_contrast,
    }
}

#[test]
fn super_alt_h_on_the_login_screen_asks_and_switches_through_the_login_manager() {
    let classic = repriselogin::Interface::Classic;
    let (mut h, mut d) = login_with(classic, vec![user("anna")], |_| {});
    super_alt_h(&mut h);
    high_contrast_yes(&mut h, "Turn on High Contrast?");
    assert_eq!(d.heard(), GreeterRequest::HighContrast { on: true });
    assert!(
        !crate::highcontrast::is_on(&h.state.config),
        "it waits for the greeting"
    );
    assert_eq!(model(&h).name.text(), "", "the H types nothing");
    d.says(
        &mut h,
        GreeterReply::Greeting(greeting_in(classic, Some(true))),
    );
    assert!(crate::highcontrast::is_on(&h.state.config));
    assert_eq!(
        h.state.config.color_scheme.as_deref(),
        Some("High Contrast Black")
    );
    assert_eq!(
        crate::logonview::backdrop(&h.state),
        Some(reprisekit::theme::Color::rgb(0, 0, 0).as_f32()),
        "the screen draws on High Contrast Black's desktop colour"
    );
    super_alt_h(&mut h);
    high_contrast_yes(&mut h, "Turn off High Contrast?");
    assert_eq!(d.heard(), GreeterRequest::HighContrast { on: false });
    d.says(&mut h, GreeterReply::Greeting(greeting_in(classic, None)));
    assert!(!crate::highcontrast::is_on(&h.state.config));
    assert_eq!(
        h.state.config.theme,
        reprisekit::interfaces::theme_for(Interface::Classic)
    );
}

#[test]
fn the_ease_of_access_button_asks_the_same_question() {
    for i in [
        repriselogin::Interface::Classic,
        repriselogin::Interface::Blue,
        repriselogin::Interface::Glass,
    ] {
        let (mut h, mut d) = login_with(i, vec![user("anna")], |_| {});
        click_part(&mut h, Part::EaseOfAccess);
        high_contrast_yes(&mut h, "Turn on High Contrast?");
        assert_eq!(
            d.heard(),
            GreeterRequest::HighContrast { on: true },
            "{i:?}"
        );
    }
}

#[test]
fn blue_switched_to_high_contrast_becomes_classic_and_back() {
    let blue = repriselogin::Interface::Blue;
    let (mut h, mut d) = login_with(blue, vec![user("anna")], |_| {});
    d.says(
        &mut h,
        GreeterReply::Greeting(greeting_in(blue, Some(true))),
    );
    assert_eq!(h.state.config.interface, Interface::Classic);
    assert_eq!(model(&h).interface, Interface::Classic);
    assert!(model(&h).offers_ease_of_access());
    assert!(crate::highcontrast::is_on(&h.state.config));
    let covers = |h: &Harness| h.state.greeter.login.as_ref().unwrap().view.covers.len();
    assert_eq!(covers(&h), 1, "the screen keeps its one cover");
    d.says(&mut h, GreeterReply::Greeting(greeting_in(blue, None)));
    assert_eq!(h.state.config.interface, Interface::Blue);
    assert_eq!(model(&h).interface, Interface::Blue);
    assert_eq!(covers(&h), 1);
}

#[test]
fn blue_switched_to_high_contrast_mid_login_cancels_it_and_starts_classic_afresh() {
    let blue = repriselogin::Interface::Blue;
    let (mut h, mut d) = login_with(blue, vec![user("anna")], |_| {});
    on_password(&mut h, blue);
    tap(&mut h, &[KEY_P, KEY_W, ENTER]);
    assert_eq!(
        d.heard(),
        GreeterRequest::CreateSession {
            user: "anna".into()
        }
    );
    d.says(&mut h, secret("Password:"));
    assert_eq!(d.heard(), answered("pw"));
    assert!(model(&h).busy);
    d.says(
        &mut h,
        GreeterReply::Greeting(greeting_in(blue, Some(true))),
    );
    assert_eq!(model(&h).interface, Interface::Classic);
    assert!(!model(&h).busy, "the Classic screen starts afresh");
    assert_eq!(model(&h).password.text(), "");
    d.says(&mut h, secret("Token:"));
    assert_eq!(
        d.heard(),
        GreeterRequest::CancelSession,
        "the cancel waits out the answer's reply"
    );
    assert_eq!(model(&h).prompt, None, "the fresh screen asks nothing");
}

#[test]
fn switching_glass_to_high_contrast_keeps_the_typed_password() {
    let glass = repriselogin::Interface::Glass;
    let (mut h, mut d) = login_with(glass, vec![user("anna")], |_| {});
    tap(&mut h, &[KEY_P, KEY_W]);
    d.says(
        &mut h,
        GreeterReply::Greeting(greeting_in(glass, Some(true))),
    );
    assert_eq!(
        h.state.config.glass.contrast,
        Some(reprisekit::glass::contrast::Contrast::Black)
    );
    assert_eq!(model(&h).password.text(), "pw");
}
