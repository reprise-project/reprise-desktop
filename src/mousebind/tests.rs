use super::*;
use crate::desktops::Step;
use crate::harness::{Harness, TestClient};
use crate::keys::{MOD_CTRL, MOD_LOGO, MOD_SHIFT};
use smithay::backend::input::{Axis, InputTime};
use smithay::input::pointer::AxisFrame;

const KEY_LEFTCTRL: u32 = 29;
const KEY_LEFTMETA: u32 = 125;
const LEFT: u32 = 0x110;
const BACK: u32 = 0x113;

fn binds() -> Vec<Keybind> {
    let bind = |mods, m, action| Keybind {
        mods,
        trigger: Trigger::Mouse(m),
        action,
    };
    vec![
        bind(
            MOD_LOGO | MOD_CTRL,
            Mouse::WheelUp,
            Action::Desktop(Step::Prev),
        ),
        bind(
            MOD_LOGO | MOD_CTRL,
            Mouse::WheelDown,
            Action::Desktop(Step::Next),
        ),
        bind(MOD_LOGO, Mouse::Button(BACK), Action::Run),
        bind(
            MOD_LOGO | MOD_SHIFT,
            Mouse::Button(BACK),
            Action::Screenshot,
        ),
    ]
}

#[test]
fn a_mouse_bind_matches_its_trigger_and_modifiers_exactly() {
    let m = Modes::default();
    let next = vec![Action::Desktop(Step::Next)];
    assert_eq!(
        mouse_route(&m, MOD_LOGO | MOD_CTRL, Mouse::WheelDown, &binds()),
        next
    );
    assert_eq!(mouse_route(&m, MOD_LOGO, Mouse::WheelDown, &binds()), []);
    assert_eq!(
        mouse_route(&m, MOD_LOGO, Mouse::Button(BACK), &binds()),
        [Action::Run]
    );
    assert_eq!(
        mouse_route(&m, MOD_LOGO, Mouse::Button(BACK + 1), &binds()),
        [],
        "Forward is bound to nothing"
    );
}

#[test]
fn no_mouse_bind_runs_at_the_lock_under_a_capture_or_mid_drag() {
    let modes = [
        Modes {
            locked: true,
            ..Modes::default()
        },
        Modes {
            greeter: true,
            ..Modes::default()
        },
        Modes {
            captured: true,
            ..Modes::default()
        },
        Modes {
            dragging: true,
            ..Modes::default()
        },
        Modes {
            pointer_move: true,
            ..Modes::default()
        },
        Modes {
            switcher_open: true,
            ..Modes::default()
        },
        Modes {
            menus_open: true,
            ..Modes::default()
        },
    ];
    for m in modes {
        assert_eq!(
            mouse_route(&m, MOD_LOGO | MOD_CTRL, Mouse::WheelDown, &binds()),
            [],
            "{m:?}"
        );
    }
}

#[test]
fn a_shortcuts_inhibitor_keeps_the_mouse_binds_a_dialog_keeps() {
    let m = Modes {
        shortcuts_inhibited: true,
        ..Modes::default()
    };
    assert_eq!(mouse_route(&m, MOD_LOGO, Mouse::Button(BACK), &binds()), []);
    assert_eq!(
        mouse_route(&m, MOD_LOGO | MOD_SHIFT, Mouse::Button(BACK), &binds()),
        [Action::Screenshot],
        "a screenshot passes, as its key bind does"
    );
}

fn desktop_harness(extra: &str) -> (Harness, TestClient) {
    let cfg = crate::config::Config::parse(&format!("[workspaces]\ncount = 4\n{extra}")).unwrap();
    let mut h = Harness::with_config(cfg);
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 400, 300);
    let w = h.state.win(t.id).expect("the window");
    let client = w.geom.client;
    let (x, y) = (w.x + client.x + 50, w.y + client.y + 50);
    h.pointer_to(f64::from(x), f64::from(y));
    (h, c)
}

fn turn(h: &mut Harness, source: AxisSource, v120: i32) {
    let frame = AxisFrame::new(InputTime::now())
        .source(source)
        .value(Axis::Vertical, f64::from(v120) / 8.0)
        .v120(Axis::Vertical, v120);
    h.state.handle_wheel(frame);
}

fn hold_super_ctrl(h: &mut Harness, down: bool) {
    h.key(KEY_LEFTMETA, down);
    h.key(KEY_LEFTCTRL, down);
}

#[test]
fn super_ctrl_and_a_wheel_notch_switch_desktops_and_the_window_hears_no_scroll() {
    let (mut h, mut c) = desktop_harness("");
    hold_super_ctrl(&mut h, true);
    turn(&mut h, AxisSource::Wheel, 120);
    assert_eq!(
        h.state.desktops.current, 1,
        "one notch down, one desktop on"
    );
    turn(&mut h, AxisSource::Wheel, 240);
    assert_eq!(h.state.desktops.current, 3, "two notches, two desktops");
    turn(&mut h, AxisSource::Wheel, -120);
    assert_eq!(h.state.desktops.current, 2);
    h.roundtrip(&mut c);
    assert_eq!(c.side.axes, [], "the notches were the bind's");
    hold_super_ctrl(&mut h, false);
    h.state.switch_desktop(0);
    h.roundtrip(&mut c);
    c.side.axes.clear();
    turn(&mut h, AxisSource::Wheel, 120);
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.desktops.current, 0,
        "a plain wheel switches nothing"
    );
    assert!(c.side.axes.iter().any(|&(v, _)| v), "it scrolls the window");
}

#[test]
fn a_wheel_notch_that_wakes_the_screen_runs_no_bind() {
    let (mut h, mut c) = desktop_harness("");
    hold_super_ctrl(&mut h, true);
    crate::idle::screen_off(&mut h.state);
    let notch = AxisFrame::new(InputTime::now())
        .source(AxisSource::Wheel)
        .value(Axis::Vertical, 15.0)
        .v120(Axis::Vertical, 120);
    h.from(crate::inputproto::InputSource::Physical, |s| {
        crate::idle::notify_activity(s);
        s.handle_wheel(notch);
    });
    h.roundtrip(&mut c);
    assert_eq!(h.state.desktops.current, 0, "the waking notch only wakes");
    assert_eq!(c.side.axes, [], "and scrolls nothing");
    turn(&mut h, AxisSource::Wheel, 120);
    assert_eq!(h.state.desktops.current, 1, "the next notch switches");
}

#[test]
fn a_high_resolution_wheel_switches_once_per_whole_notch() {
    let (mut h, mut c) = desktop_harness("");
    hold_super_ctrl(&mut h, true);
    turn(&mut h, AxisSource::Wheel, 60);
    assert_eq!(h.state.desktops.current, 0, "half a notch");
    turn(&mut h, AxisSource::Wheel, 90);
    assert_eq!(h.state.desktops.current, 1, "the second half, 30 over");
    turn(&mut h, AxisSource::Wheel, 90);
    assert_eq!(h.state.desktops.current, 2, "the 30 carried");
    h.roundtrip(&mut c);
    assert_eq!(c.side.axes, [], "no part notch reaches the window");
}

#[test]
fn a_touchpad_scroll_never_fires_a_mouse_bind() {
    let (mut h, mut c) = desktop_harness("");
    hold_super_ctrl(&mut h, true);
    for source in [AxisSource::Finger, AxisSource::Continuous] {
        let frame = AxisFrame::new(InputTime::now())
            .source(source)
            .value(Axis::Vertical, 40.0);
        h.state.handle_wheel(frame);
    }
    h.roundtrip(&mut c);
    assert_eq!(h.state.desktops.current, 0);
    assert!(!c.side.axes.is_empty(), "the window scrolls");
}

#[test]
fn a_bound_button_takes_its_press_and_release_from_the_window() {
    let (mut h, mut c) =
        desktop_harness("[[keybinds]]\nkeys = \"Super+Back\"\naction = \"desktop-next\"\n");
    h.key(KEY_LEFTMETA, true);
    h.button(BACK, true);
    assert_eq!(h.state.desktops.current, 1);
    h.key(KEY_LEFTMETA, false);
    h.button(BACK, false);
    h.roundtrip(&mut c);
    assert_eq!(c.side.buttons, [], "neither the press nor its release");
    assert!(
        !h.state.key_input.super_tap_armed,
        "Super's release opens no Start menu"
    );
    h.state.switch_desktop(0);
    h.button(BACK, true);
    h.button(BACK, false);
    h.roundtrip(&mut c);
    assert_eq!(h.state.desktops.current, 0, "Back alone is the window's");
    assert_eq!(c.side.buttons, [(BACK, true), (BACK, false)]);
}

#[test]
fn no_mouse_bind_fires_while_a_button_holds_the_pointer() {
    let (mut h, mut c) =
        desktop_harness("[[keybinds]]\nkeys = \"Super+Back\"\naction = \"desktop-next\"\n");
    h.button(LEFT, true);
    h.key(KEY_LEFTMETA, true);
    h.button(BACK, true);
    h.button(BACK, false);
    turn(&mut h, AxisSource::Wheel, 120);
    h.key(KEY_LEFTMETA, false);
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.desktops.current, 0,
        "the window's click grab holds the pointer"
    );
    assert!(c.side.buttons.contains(&(BACK, true)));
}

#[test]
fn no_mouse_bind_fires_at_the_lock() {
    let (mut h, _c) = desktop_harness("");
    h.state.lock.helpers = crate::lockview::Helpers {
        finger: |_| None,
        ..Default::default()
    };
    crate::lockview::lock(&mut h.state);
    hold_super_ctrl(&mut h, true);
    turn(&mut h, AxisSource::Wheel, 120);
    assert_eq!(h.state.desktops.current, 0);
}

fn tick(h: &mut Harness, device: &str, ms: u32, v120: i32) {
    let frame = AxisFrame::new(InputTime::from_millis(ms))
        .source(AxisSource::Wheel)
        .value(Axis::Vertical, f64::from(v120) / 8.0)
        .v120(Axis::Vertical, v120);
    let rest = h
        .state
        .wheel_binds(Some(device.into()), frame, [0.0, f64::from(v120)]);
    assert!(rest.is_none(), "a bound turn is used up");
}

#[test]
fn a_part_notch_starts_afresh_after_a_pause_on_another_wheel_or_under_other_modifiers() {
    const KEY_LEFTALT: u32 = 56;
    let (mut h, _c) = desktop_harness(
        "[[keybinds]]\nkeys = \"Super+Alt+WheelDown\"\naction = \"desktop-next\"\n",
    );
    hold_super_ctrl(&mut h, true);
    tick(&mut h, "a", 1000, 105);
    tick(&mut h, "a", 2001, 15);
    assert_eq!(h.state.desktops.current, 0, "1001 ms on, the 105 is gone");
    tick(&mut h, "b", 2100, 105);
    assert_eq!(h.state.desktops.current, 0, "the other wheel starts at 0");
    tick(&mut h, "b", 2200, 15);
    assert_eq!(h.state.desktops.current, 1, "the same wheel adds up");
    tick(&mut h, "b", 2300, 105);
    h.key(KEY_LEFTCTRL, false);
    h.key(KEY_LEFTALT, true);
    tick(&mut h, "b", 2400, 15);
    assert_eq!(h.state.desktops.current, 1, "Super+Alt starts at 0");
    tick(&mut h, "b", 2500, 105);
    assert_eq!(h.state.desktops.current, 2);
}

#[test]
fn a_bound_axis_leaves_the_other_axis_of_the_turn_to_the_window() {
    let (mut h, _c) = desktop_harness("");
    hold_super_ctrl(&mut h, true);
    let frame = AxisFrame::new(InputTime::now())
        .source(AxisSource::Wheel)
        .value(Axis::Vertical, 15.0)
        .v120(Axis::Vertical, 120)
        .value(Axis::Horizontal, 15.0)
        .v120(Axis::Horizontal, 120);
    let rest = h.state.wheel_binds(None, frame, [120.0, 120.0]);
    assert_eq!(h.state.desktops.current, 1);
    let rest = rest.expect("WheelRight is bound to nothing");
    assert_eq!(rest.axis, (15.0, 0.0), "only the sideways scroll");
    assert_eq!(rest.v120, Some((120, 0)));
}

#[test]
fn a_sticky_chord_holds_through_a_high_resolution_notch() {
    let (mut h, mut c) = desktop_harness("");
    h.state.config.accessibility.sticky_keys = true;
    h.state.aids_configured();
    for k in [KEY_LEFTMETA, KEY_LEFTCTRL] {
        h.key(k, true);
        h.key(k, false);
    }
    for _ in 0..7 {
        turn(&mut h, AxisSource::Wheel, 15);
    }
    assert_eq!(h.state.desktops.current, 0, "seven eighths of a notch");
    assert_eq!(h.state.held_mods(), MOD_LOGO | MOD_CTRL, "still latched");
    turn(&mut h, AxisSource::Wheel, 15);
    assert_eq!(h.state.desktops.current, 1);
    assert_eq!(h.state.held_mods(), 0, "the notch used the latch up");
    h.roundtrip(&mut c);
    assert_eq!(c.side.axes, [], "no part notch reaches the window");
}

#[test]
fn a_press_whose_bound_release_was_lost_hands_the_next_release_to_the_window() {
    let (mut h, mut c) =
        desktop_harness("[[keybinds]]\nkeys = \"Super+Back\"\naction = \"desktop-next\"\n");
    h.key(KEY_LEFTMETA, true);
    h.button(BACK, true);
    h.key(KEY_LEFTMETA, false);
    assert_eq!(h.state.desktops.current, 1);
    h.state.switch_desktop(0);
    h.button(BACK, true);
    h.button(BACK, false);
    h.roundtrip(&mut c);
    assert_eq!(c.side.buttons, [(BACK, true), (BACK, false)]);
}
