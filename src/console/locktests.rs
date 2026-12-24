use std::process::Command;
use std::time::{Duration, Instant};

use reprisekit::logon::UserNote;
use reprisekit::raster::Canvas;
use smithay::input::keyboard::xkb::{self, compose};

use super::Side;
use super::tests::{in_lock_mode, in_lock_mode_with, under_lock_layer};
use crate::compose::Compose;
use crate::config::Config;
use crate::harness::Harness;
use crate::inputproto::InputSource;
use crate::lock;
use crate::lockfinger::{self, PasswordFor};
use crate::lockview::{self, Helpers};
use crate::startmenu::StartRow;
use reprisebus::view::View;

const E: u32 = 18;
pub(super) const ENTER: u32 = 28;
const L: u32 = 38;
const APOSTROPHE: u32 = 40;
const X: u32 = 45;
const CTRL: u32 = 29;
const SUPER: u32 = 125;
/// "hunter2" as evdev codes.
pub(super) const HUNTER2: [u32; 7] = [35, 22, 49, 20, 18, 19, 3];

fn covers(h: &Harness, side: Side) -> Vec<String> {
    (h.state.lock.on(side).iter())
        .flat_map(|l| l.covered())
        .collect()
}

fn field(h: &Harness, side: Side) -> String {
    let l = h.state.lock.on(side).expect("the side is locked");
    l.input().to_owned()
}

pub(super) fn sh(script: &str) -> Command {
    let mut c = Command::new("sh");
    c.arg("-c").arg(script);
    c
}

/// The password conversation takes "hunter2"; no fingerprint conversation runs.
pub(super) fn hunter2(h: &mut Harness) {
    h.state.lock.helpers = Helpers {
        password: |_, _| sh(r#"read p; [ "$p" = hunter2 ] && echo '= 0' || echo '= 7'"#),
        finger: |_| None,
        ..Helpers::default()
    };
}

pub(super) fn tap(h: &mut Harness, codes: &[u32]) {
    for &c in codes {
        h.key(c, true);
        h.key(c, false);
    }
}

fn remote_submit(h: &mut Harness, password: &str) {
    h.from(InputSource::Remote, |s| lockview::type_text(s, password));
    h.remote_key(ENTER, true);
    h.remote_key(ENTER, false);
}

fn verifying(h: &Harness, side: Side) -> bool {
    h.state.lock.on(side).is_some_and(|l| l.verifying())
}

/// Turn the loop until neither side is verifying (or 5 s pass).
pub(super) fn settle(h: &mut Harness) {
    let end = Instant::now() + Duration::from_secs(5);
    while verifying(h, Side::Console) || verifying(h, Side::Remote) {
        assert!(Instant::now() < end, "the checks end");
        h.run_for(5);
    }
}

fn message(h: &Harness, side: Side) -> Option<String> {
    h.state.lock.on(side)?.message()
}

fn assert_remote_locked(h: &Harness) {
    assert!(h.state.desktop_locked(), "the remote side is locked");
    assert_eq!(covers(h, Side::Remote), ["REMOTE-1"]);
    assert_eq!(covers(h, Side::Console), ["eDP-1"]);
}

#[test]
fn the_remote_idle_lock_covers_the_remote_screens_only() {
    let mut config = Config::default();
    config.idle.lock_after = 0;
    config.idle.lock_fade = 0;
    config.idle.screen_off_after = 0;
    config.idle.suspend_after = 0;
    config.idle.blank_after = 0;
    let (mut h, _portal, _lock) = in_lock_mode_with(config);
    // The countdown starts here: the setup may take longer than lock_after.
    h.state.config.idle.lock_after = 1;
    let active = Instant::now();
    h.from(InputSource::Remote, crate::idle::notify_activity);
    crate::idle::config_changed(&mut h.state);
    assert!(!h.state.desktop_locked());
    h.until("the idle lock", |s| s.desktop_locked());
    assert!(
        active.elapsed() >= Duration::from_secs(1),
        "locked after lock_after"
    );
    assert_remote_locked(&h);
    let remote = &crate::virtualout::remote_outputs(&h.state)[0];
    let area = reprisescene::output_rect(remote).expect("in the layout");
    let leaves = h.state.scene.leaves_in(area);
    assert!(
        leaves.iter().any(|&n| under_lock_layer(&h, n)),
        "a capture of REMOTE-1 shows its cover"
    );
}

#[test]
fn start_lock_from_the_remote_locks_the_remote_side() {
    let (mut h, _portal, _lock) = in_lock_mode();
    h.from(InputSource::Remote, |s| s.start_row(StartRow::Lock));
    assert_remote_locked(&h);
}

#[test]
fn the_remote_lock_key_locks_the_remote_side() {
    let (mut h, _portal, _lock) = in_lock_mode();
    h.remote_key(SUPER, true);
    h.remote_key(L, true);
    h.remote_key(L, false);
    h.remote_key(SUPER, false);
    assert_remote_locked(&h);
}

#[test]
fn the_remote_password_unlocks_the_remote_side_and_not_the_console() {
    let (mut h, _portal, _lock) = in_lock_mode();
    hunter2(&mut h);
    h.from(InputSource::Remote, lockview::lock_desktop);
    h.from(InputSource::Remote, |s| lockview::type_text(s, "hunter2"));
    assert_eq!(field(&h, Side::Remote), "hunter2");
    assert_eq!(field(&h, Side::Console), "", "the console's field is apart");
    h.remote_key(ENTER, true);
    h.remote_key(ENTER, false);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state.desktop_locked() {
        assert!(std::time::Instant::now() < end, "the remote side unlocks");
        h.run_for(5);
    }
    assert!(h.state.console_locked(), "the console stays locked");
    assert_eq!(covers(&h, Side::Console), ["eDP-1"]);
    let console = h.state.lock.console.as_ref().unwrap();
    assert!(!console.verifying() && console.pending.is_none());
}

#[test]
fn a_remote_password_that_must_be_changed_unlocks_with_a_notice_and_no_back_off() {
    let (mut h, _portal, _lock) = in_lock_mode();
    h.state.lock.helpers = Helpers {
        password: |_, _| sh(r#"read p; [ "$p" = hunter2 ] && echo '= 12' || echo '= 7'"#),
        finger: |_| None,
        ..Helpers::default()
    };
    for _ in 0..5 {
        h.from(InputSource::Remote, lockview::lock_desktop);
        remote_submit(&mut h, "hunter2");
        settle(&mut h);
        assert!(!h.state.desktop_locked(), "the remote side unlocks");
    }
    assert!(h.state.console_locked(), "the console stays locked");
    assert!(
        crate::notifyview::balloon_up(&h.state),
        "a notice says the password has expired"
    );
    assert!(
        (h.state.lock.remote_backoff.wait(Instant::now())).is_zero(),
        "no unlock counts as a failure"
    );
}

#[test]
fn lock_mode_publishes_only_the_remote_sides_lock() {
    let (mut h, _portal, _lock) = in_lock_mode();
    let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
    let sent = |h: &mut Harness| -> Vec<bool> {
        h.dispatch();
        (std::iter::from_fn(|| heard.try_recv().ok()))
            .filter_map(|c| match c {
                crate::tray::TrayCommand::Locked(l) => Some(l),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        sent(&mut h),
        [false],
        "unlocked while only the console is locked"
    );
    lockview::lock_remote(&mut h.state);
    assert_eq!(sent(&mut h), [true]);
    assert!(sent(&mut h).is_empty(), "once per change");
}

fn views_sent(
    h: &mut Harness,
    heard: &async_channel::Receiver<crate::tray::TrayCommand>,
) -> Vec<View> {
    h.dispatch();
    (std::iter::from_fn(|| heard.try_recv().ok()))
        .filter_map(|c| match c {
            crate::tray::TrayCommand::View(v) => Some(v),
            _ => None,
        })
        .collect()
}

const SEEN: View = View {
    viewed: true,
    locked: false,
};

#[test]
fn lock_mode_publishes_the_remote_view_unlocked_until_the_remote_side_locks() {
    let (mut h, mut portal, lock) = in_lock_mode();
    let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
    assert!(h.state.console_locked());
    assert_eq!(views_sent(&mut h, &heard), [SEEN], "the client sees it");
    lockview::lock_remote(&mut h.state);
    let locked = View {
        viewed: true,
        locked: true,
    };
    assert_eq!(views_sent(&mut h, &heard), [locked]);
    assert!(views_sent(&mut h, &heard).is_empty(), "once per change");

    lock.object.destroy();
    h.roundtrip(&mut portal);
    assert!(!super::remote_side(&h.state));
    assert!(views_sent(&mut h, &heard).is_empty());
    assert_eq!(h.state.view(), locked, "the console seen, locked");
}

#[test]
fn a_session_off_the_seat_is_seen_while_a_lock_mode_client_is_joined() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
    assert_eq!(views_sent(&mut h, &heard), [SEEN], "the console in front");
    lockview::seat_away(&mut h.state, true);
    lockview::lock(&mut h.state);
    let unseen = View {
        viewed: false,
        locked: true,
    };
    assert_eq!(views_sent(&mut h, &heard), [unseen], "nobody sees it");

    let mut portal = h.connect_portal();
    let lock = portal.lock_screen();
    lock.set_layout(&[(0, 0, 1280, 720, 100)]);
    h.roundtrip(&mut portal);
    assert_eq!(views_sent(&mut h, &heard), [SEEN], "a client joined");
    lock.object.destroy();
    h.roundtrip(&mut portal);
    assert_eq!(views_sent(&mut h, &heard), [unseen], "the client left");
}

#[test]
fn a_session_off_the_seat_is_seen_while_a_remote_client_drives_it() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
    assert_eq!(views_sent(&mut h, &heard), [SEEN], "the console in front");
    lockview::seat_away(&mut h.state, true);
    let unseen = View {
        viewed: false,
        locked: false,
    };
    assert_eq!(views_sent(&mut h, &heard), [unseen], "nobody sees it");

    let peer = h.ei_remote_session();
    assert!(h.state.remote_controlled());
    assert_eq!(views_sent(&mut h, &heard), [SEEN], "its client sees it");
    drop(peer);
    h.run_for(20);
    assert!(!h.state.remote_controlled());
    assert_eq!(views_sent(&mut h, &heard), [unseen], "the client left");
}

#[test]
fn leaving_lock_mode_drops_the_remote_lock() {
    let (mut h, mut portal, lock) = in_lock_mode();
    lockview::lock_remote(&mut h.state);
    assert!(h.state.lock.remote.is_some());
    lock.object.destroy();
    h.roundtrip(&mut portal);
    assert!(!super::remote_side(&h.state), "lock mode ends");
    assert!(h.state.lock.remote.is_none(), "the remote lock goes");
    assert!(h.state.console_locked(), "the console lock stays");
    assert_eq!(covers(&h, Side::Console), ["eDP-1"]);
}

fn console_note(h: &Harness) -> Option<UserNote> {
    let l = h.state.lock.console.as_ref().expect("locked");
    l.view.model.users[0].note
}

/// The console's lock screen as shown, and as its model draws whole with `note` and with no note.
fn console_screens(h: &Harness, note: UserNote) -> [Canvas; 3] {
    let o = h.state.console_primary().expect("a monitor");
    let b = h.state.layout_box(Some(&o));
    let s = h.state.draw_scale_at(Some(&o));
    let theme = h.state.config.theme.scaled(s);
    let v = &h.state.lock.console.as_ref().expect("locked").view;
    let whole = |note: Option<UserNote>| {
        let mut m = v.model.clone();
        m.users[0].note = note;
        crate::logonview::screen(&mut m, &theme, &h.state.text, b, s).1
    };
    let shown = v.shown.clone().expect("the screen was drawn");
    [shown, whole(Some(note)), whole(None)]
}

#[test]
fn the_console_lock_notes_the_user_connected_remotely_while_lock_mode_lasts() {
    for interface in ["classic", "blue", "glass"] {
        let config = format!("[appearance]\ninterface = \"{interface}\"\n");
        let mut h = Harness::with_config(Config::parse(&config).unwrap());
        h.output("eDP-1", 1920, 1080);
        lockview::lock(&mut h.state);
        h.state.lock.console.as_mut().unwrap().view.play = None;
        lockview::redraw(&mut h.state);
        let notes = [UserNote::Locked, UserNote::Remote, UserNote::Locked];
        let mut portal = h.connect_portal();
        let lock = portal.lock_screen();
        for (i, note) in notes.into_iter().enumerate() {
            match i {
                1 => lock.set_layout(&[(0, 0, 1280, 720, 100)]),
                2 => lock.object.destroy(),
                _ => {}
            }
            h.roundtrip(&mut portal);
            assert_eq!(super::remote_side(&h.state), i == 1);
            assert_eq!(console_note(&h), Some(note), "{interface} step {i}");
            let [shown, whole, bare] = console_screens(&h, note);
            assert!(
                shown == whole,
                "{interface} step {i}: the screen shown is the one drawn whole, apart in {:?}",
                shown.differing_rect(&whole)
            );
            assert_eq!(
                whole != bare,
                interface != "classic",
                "{interface}: a tile shows {:?} under the name; Classic's dialog has no tile",
                note.text()
            );
        }
    }
}

#[test]
fn the_console_lock_says_since_when_a_remote_client_holds_the_session() {
    use crate::taskbar::{TEST_CLOCK, clock_now, short_date_text, time_text};
    use reprisekit::logon::{RemoteSince, text::remote_in_use};
    let (mut h, mut portal, lock) = in_lock_mode();
    let began = clock_now();
    let said = |h: &Harness| {
        let l = h.state.lock.console.as_ref().expect("locked");
        l.view.model.said()
    };
    let today = RemoteSince {
        time: time_text(began),
        date: None,
        clients: Vec::new(),
    };
    assert_eq!(said(&h), Some(remote_in_use(&today)));
    TEST_CLOCK.set(began + 24 * 60 * 60);
    crate::lockview::clock_ticked(&mut h.state);
    let yesterday = RemoteSince {
        date: Some(short_date_text(began)),
        ..today
    };
    assert_eq!(
        said(&h),
        Some(remote_in_use(&yesterday)),
        "a day on, the notice gives the date"
    );
    lock.object.destroy();
    h.roundtrip(&mut portal);
    assert_eq!(
        said(&h),
        Some(reprisekit::logon::text::locked_heading()),
        "lock mode over, the lock is the computer's own"
    );
}

#[test]
fn the_console_lock_names_the_addresses_the_portal_sets() {
    use reprisekit::logon::{RemoteSince, text::remote_in_use};
    let (mut h, mut portal, lock) = in_lock_mode();
    let said = |h: &Harness| {
        let l = h.state.lock.console.as_ref().expect("locked");
        l.view.model.said()
    };
    let from = |clients: &[&str]| {
        let mut since = h
            .state
            .lock
            .console
            .as_ref()
            .unwrap()
            .view
            .model
            .remote_since
            .clone();
        let since: &mut RemoteSince = since.as_mut().expect("the remote notice");
        since.clients = clients.iter().map(|c| c.to_string()).collect();
        Some(remote_in_use(since))
    };
    let (none, one, two) = (
        from(&[]),
        from(&["192.0.2.7"]),
        from(&["192.0.2.7", "192.0.2.8"]),
    );
    assert_eq!(said(&h), none, "no address before set_clients");
    lock.object
        .set_clients("192.0.2.7 ::ffff:192.0.2.8 <b>x</b> 192.0.2.7".into());
    h.roundtrip(&mut portal);
    assert_eq!(said(&h), two, "each IP address once, a mapped one as IPv4");
    let shown = said(&h).unwrap_or_default();
    assert!(
        shown.contains("at 192.0.2.7 and one other computer"),
        "{shown}"
    );
    lock.object
        .set_clients(format!("192.0.2.7 {}", " ".repeat(1024)));
    h.roundtrip(&mut portal);
    assert_eq!(said(&h), two, "a list over 1024 bytes is ignored");
    lock.object.set_clients("192.0.2.7".into());
    h.roundtrip(&mut portal);
    assert_eq!(said(&h), one, "each set replaces the last");
    let late = portal.lock_screen();
    late.object.set_clients("198.51.100.1".into());
    h.roundtrip(&mut portal);
    assert_eq!(
        said(&h),
        one,
        "an object not holding lock mode sets nothing"
    );
    late.object.destroy();
    lock.object.destroy();
    h.roundtrip(&mut portal);
    assert!(
        h.state.console.clients.is_empty(),
        "lock mode over, forgotten"
    );
}

#[test]
fn a_physical_dead_key_never_combines_with_a_remote_key() {
    let mut config = Config::default();
    config.keyboard.layout = "us".into();
    config.keyboard.variant = "intl".into();
    let (mut h, _portal, _lock) = in_lock_mode_with(config);
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let table = compose::Table::new_from_buffer(
        &ctx,
        "<dead_acute> <e> : \"é\"\n",
        "C",
        compose::FORMAT_TEXT_V1,
        compose::COMPILE_NO_FLAGS,
    )
    .expect("the table compiles");
    h.state.lock.console.as_mut().unwrap().view.compose = Some(Compose::over(&table));
    h.state.compose = Some(table);
    h.from(InputSource::Remote, lockview::lock_desktop);
    h.key(APOSTROPHE, true);
    h.key(APOSTROPHE, false);
    h.remote_key(E, true);
    h.remote_key(E, false);
    assert_eq!(field(&h, Side::Remote), "e", "the remote types a plain e");
    assert_eq!(field(&h, Side::Console), "", "the dead key waits");
    h.key(E, true);
    h.key(E, false);
    assert_eq!(field(&h, Side::Console), "é");
}

#[test]
fn the_computers_keys_follow_a_changed_layout_and_keep_their_modifiers() {
    const Y: u32 = 21;
    const LEFT_SHIFT: u32 = 42;
    const CAPS_LOCK: u32 = 58;
    let mut config = Config::default();
    config.keyboard.layout = "us".into();
    let (mut h, _portal, _lock) = in_lock_mode_with(config);
    let set = |h: &mut Harness, layout: &str| {
        h.state.config.keyboard.layout = layout.into();
        h.state.apply_keyboard();
    };
    set(&mut h, "de");
    tap(&mut h, &[Y]);
    h.key(LEFT_SHIFT, true);
    set(&mut h, "us");
    tap(&mut h, &[Y]);
    h.key(LEFT_SHIFT, false);
    tap(&mut h, &[Y, CAPS_LOCK]);
    set(&mut h, "de");
    assert!(h.state.console.keys.caps_lock, "Caps Lock stays on");
    tap(&mut h, &[Y]);
    assert_eq!(field(&h, Side::Console), "zYyZ");
}

#[test]
fn the_remote_screen_checks_its_password_under_the_remote_service() {
    let rdp = lockfinger::password_command("alice", PasswordFor::RemoteDesktop);
    let args: Vec<_> = rdp.get_args().collect();
    assert_eq!(args, ["--rdp-password-conversation=alice"]);
    let (mut h, _portal, _lock) = in_lock_mode();
    h.state.lock.helpers = Helpers {
        password: |_, purpose| match purpose {
            PasswordFor::RemoteDesktop => {
                sh(r#"read p; [ "$p" = hunter2 ] && echo '= 0' || echo '= 7'"#)
            }
            PasswordFor::Unlock => sh("read p; echo '= 7'"),
        },
        finger: |_| None,
        ..Helpers::default()
    };
    h.from(InputSource::Remote, lockview::lock_desktop);
    remote_submit(&mut h, "hunter2");
    settle(&mut h);
    assert!(
        !h.state.desktop_locked(),
        "the remote service takes the password"
    );
}

#[test]
fn remote_unlock_failures_back_off() {
    let (mut h, _portal, _lock) = in_lock_mode();
    hunter2(&mut h);
    h.from(InputSource::Remote, lockview::lock_desktop);
    let mut fourth = (Instant::now(), Instant::now());
    for _ in 0..4 {
        let sent = Instant::now();
        remote_submit(&mut h, "nope");
        fourth = (sent, Instant::now());
        settle(&mut h);
        assert_eq!(
            message(&h, Side::Remote).as_deref(),
            Some(lock::incorrect().as_str())
        );
    }
    let fifth = Instant::now();
    remote_submit(&mut h, "hunter2");
    let remote = h
        .state
        .lock
        .remote
        .as_ref()
        .expect("the remote side stays locked");
    assert!(remote.pending.is_none(), "the fifth try is not checked");
    // The fourth check failed within `fourth` and the fifth came after `fifth`: the 2 s wait
    // left at the fifth lies between these, and shows in whole seconds rounded up.
    let two = Duration::from_secs(2);
    let (least, most) = (
        two.saturating_sub(fourth.0.elapsed()),
        two.saturating_sub(fifth - fourth.1),
    );
    let secs = |d: Duration| d.as_secs() + u64::from(d.subsec_nanos() > 0);
    let shown = message(&h, Side::Remote).expect("a message");
    assert!(
        (secs(least)..=secs(most)).any(|s| shown == lock::backoff_text(Duration::from_secs(s))),
        "{shown:?}, {least:?} to {most:?} left of the 2 s wait"
    );
    tap(&mut h, &[X, ENTER]);
    settle(&mut h);
    assert_eq!(
        message(&h, Side::Console).as_deref(),
        Some(lock::incorrect().as_str()),
        "the console's check runs at once"
    );
}

#[test]
fn the_console_password_ends_lock_mode_and_the_remote_lock_with_it() {
    let (mut h, _portal, _lock) = in_lock_mode();
    hunter2(&mut h);
    h.from(InputSource::Remote, lockview::lock_desktop);
    tap(&mut h, &HUNTER2);
    tap(&mut h, &[ENTER]);
    settle(&mut h);
    assert!(!h.state.console_locked(), "the console unlocks");
    assert!(!super::remote_side(&h.state), "lock mode ends");
    assert!(h.state.lock.remote.is_none(), "the remote lock goes");
    assert!(!h.state.desktop_locked());
}

/// A key down when lock mode began and let go there leaves the Ctrl tap alone once it ends.
#[test]
fn a_key_let_go_in_lock_mode_leaves_the_ctrl_tap_ringing_after() {
    let mut config = Config::default();
    config.accessibility.locate_pointer = true;
    let mut h = Harness::with_config(config);
    h.output("eDP-1", 1920, 1080);
    h.key(X, true);
    let mut portal = h.connect_portal();
    let lock = portal.lock_screen();
    lock.set_layout(&[(0, 0, 1280, 720, 100)]);
    h.roundtrip(&mut portal);
    assert!(super::remote_side(&h.state));
    h.key(X, false);
    hunter2(&mut h);
    tap(&mut h, &HUNTER2);
    tap(&mut h, &[ENTER]);
    settle(&mut h);
    assert!(!super::remote_side(&h.state), "lock mode ends");
    assert!(!h.state.console_locked(), "the console unlocks");
    tap(&mut h, &[CTRL]);
    assert!(h.state.locate_rings.showing(), "a lone Ctrl tap rings");
}

/// The file both sides' checks wait for before they answer.
fn verdict_gate() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("reprise-verdict-gate-{}", std::process::id()))
}

#[test]
fn both_sides_verifying_at_once_each_get_their_own_verdict() {
    let (mut h, _portal, _lock) = in_lock_mode();
    let _ = std::fs::remove_file(verdict_gate());
    h.state.lock.helpers = Helpers {
        password: |_, _| {
            let gate = verdict_gate();
            sh(&format!(
                r#"read p; i=0; while [ ! -e '{}' ] && [ $i -lt 1000 ]; do sleep 0.01; i=$((i+1)); done; [ "$p" = hunter2 ] && echo '= 0' || echo '= 7'"#,
                gate.display()
            ))
        },
        finger: |_| None,
        ..Helpers::default()
    };
    h.from(InputSource::Remote, lockview::lock_desktop);
    remote_submit(&mut h, "hunter2");
    tap(&mut h, &[X, ENTER]);
    assert!(verifying(&h, Side::Remote) && verifying(&h, Side::Console));
    std::fs::write(verdict_gate(), b"").unwrap();
    settle(&mut h);
    let _ = std::fs::remove_file(verdict_gate());
    assert!(!h.state.desktop_locked(), "the remote side unlocks");
    assert!(h.state.console_locked(), "the console stays locked");
    assert_eq!(
        message(&h, Side::Console).as_deref(),
        Some(lock::incorrect().as_str())
    );
}

#[test]
fn a_physical_lock_key_in_lock_mode_keeps_the_console_screen_and_leaves_the_remote_side_alone() {
    let (mut h, _portal, _lock) = in_lock_mode();
    h.key(SUPER, true);
    h.key(L, true);
    h.key(L, false);
    h.key(SUPER, false);
    let console = h
        .state
        .lock
        .console
        .as_ref()
        .expect("the console stays locked");
    assert!(console.screen_shown(), "the console's screen is up");
    assert_eq!(covers(&h, Side::Console), ["eDP-1"]);
    assert!(!h.state.desktop_locked(), "the remote side stays unlocked");
    assert!(covers(&h, Side::Remote).is_empty());
}

/// Each of `codes` pressed and released through the keys object `keys`.
fn keys_tap(h: &mut Harness, keys: crate::remotekeys::KeysId, codes: &[u32]) {
    for &c in codes {
        h.state.keys_key(keys, c, true);
        h.state.keys_key(keys, c, false);
    }
}

#[test]
fn the_servers_keys_object_types_into_the_remote_lock() {
    let (mut h, _portal, _lock) = in_lock_mode();
    h.from(InputSource::Remote, lockview::lock_desktop);
    let server = h.state.keys_create(None);
    keys_tap(&mut h, server, &HUNTER2);
    assert_eq!(field(&h, Side::Remote), "hunter2");
    assert_eq!(field(&h, Side::Console), "", "the console's field is apart");
}

#[test]
fn the_servers_keys_object_types_into_the_lock_and_an_apps_does_not() {
    let mut h = Harness::with_config(Config::default());
    h.output("eDP-1", 1920, 1080);
    lockview::lock(&mut h.state);
    let server = h.state.keys_create(None);
    let app = h.state.keys_create(Some("org.example.Remote".into()));
    keys_tap(&mut h, server, &HUNTER2);
    keys_tap(&mut h, app, &[X]);
    assert_eq!(field(&h, Side::Console), "hunter2");
}

#[test]
fn the_remote_sides_lock_neither_enters_nor_fades() {
    let config = Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let (mut h, _portal, _lock) = in_lock_mode_with(config);
    hunter2(&mut h);
    h.from(InputSource::Remote, lockview::lock_desktop);
    let remote = h
        .state
        .lock
        .on(Side::Remote)
        .expect("the remote side is locked");
    assert!(
        remote.view.play.is_none(),
        "nothing plays on the remote side"
    );
    remote_submit(&mut h, "hunter2");
    settle(&mut h);
    assert!(!h.state.desktop_locked(), "the remote side unlocks");
    assert!(h.state.lock.leaving.is_empty(), "its covers go at once");
}

/// Lock mode on the computer's keyboard with `a`'s aids, an output and the remote side up.
fn lock_mode_with(a: impl FnOnce(&mut crate::config::AccessibilityConfig)) -> Harness {
    let mut config = Config::default();
    a(&mut config.accessibility);
    let mut h = Harness::with_config(config);
    h.output("eDP-1", 1920, 1080);
    h.state.aids_configured();
    h
}

fn begin_lock_mode(h: &mut Harness) -> crate::harness::TestClient {
    let mut portal = h.connect_portal();
    let lock = portal.lock_screen();
    lock.set_layout(&[(0, 0, 1280, 720, 100)]);
    h.roundtrip(&mut portal);
    assert!(super::remote_side(&h.state));
    portal
}

#[test]
fn a_key_slow_keys_holds_back_when_lock_mode_begins_never_reaches_the_console() {
    let mut h = lock_mode_with(|a| {
        a.slow_keys = true;
        a.slow_keys_delay = 100;
    });
    h.key(X, true);
    let _portal = begin_lock_mode(&mut h);
    h.key(X, false);
    h.run_for(200);
    assert_eq!(field(&h, Side::Console), "", "no x typed");
}

#[test]
fn a_key_bounced_before_lock_mode_and_let_go_in_it_comes_up_after() {
    let mut h = lock_mode_with(|a| {
        a.bounce_keys = true;
        a.bounce_keys_delay = 100;
    });
    tap(&mut h, &[X]);
    h.key(X, true);
    let _portal = begin_lock_mode(&mut h);
    h.key(X, false);
    hunter2(&mut h);
    tap(&mut h, &HUNTER2);
    tap(&mut h, &[ENTER]);
    settle(&mut h);
    assert!(!super::remote_side(&h.state), "lock mode ends");
    h.run_for(150);
    tap(&mut h, &[X]);
    let keyboard = h.state.seat.get_keyboard().unwrap();
    assert_eq!(keyboard.pressed_keys(), Default::default(), "x is up");
}

#[test]
fn in_lock_mode_only_the_remote_sides_lock_suspends_windows() {
    let (mut h, _portal, _lock) = in_lock_mode();
    hunter2(&mut h);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "app", 300, 200);
    h.roundtrip(&mut c);
    assert!(h.state.console_locked());
    assert!(!c.heard_suspended(t), "the remote side sees it");
    h.from(InputSource::Remote, lockview::lock_desktop);
    h.roundtrip(&mut c);
    assert!(c.heard_suspended(t), "the remote side's lock covers it");
    remote_submit(&mut h, "hunter2");
    settle(&mut h);
    h.roundtrip(&mut c);
    assert!(h.state.console_locked(), "the console stays locked");
    assert!(!c.heard_suspended(t), "the remote side unlocked");
}

#[test]
fn lock_mode_ending_under_the_remote_lock_never_wakes_a_window() {
    let (mut h, mut portal, lock) = in_lock_mode();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "app", 300, 200);
    h.from(InputSource::Remote, lockview::lock_desktop);
    h.roundtrip(&mut c);
    assert!(c.heard_suspended(t));
    let heard = c.side.shells[t.shell].suspended.len();
    lock.object.destroy();
    h.roundtrip(&mut portal);
    h.roundtrip(&mut c);
    assert!(h.state.console_locked(), "the console's lock stays");
    assert!(
        !c.side.shells[t.shell].suspended[heard..].contains(&false),
        "no configure wakes it"
    );
}
