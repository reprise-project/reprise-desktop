use super::*;
use crate::backend::Ask;
use crate::harness::{Harness, LEFT, TestClient};
use crate::menuview::MenuRoot;

/// TEST-1 with TEST-2 on its left, a focused window on TEST-1, a file on the desktop and two
/// keyboard layouts (a tray cell). Menu shadows fall right and down, so none reaches TEST-2. The
/// clock timer is off: a minute's redraw changes both bars.
fn on_first_of_two(interface: &str) -> (Harness, TestClient, WindowId) {
    let config = crate::config::Config::parse(&format!(
        "[appearance]\ninterface = \"{interface}\"\n[glass]\nfast_drag = false\n\
         [keyboard]\nlayout = \"us,de\"\n"
    ))
    .expect("config");
    let mut h = Harness::with_config(config);
    h.state.apply_keyboard();
    h.output("TEST-1", 1024, 768);
    h.add_output("TEST-2", 1024, 768, Some((-1024, 0)));
    h.dispatch();
    if let Some(t) = h.state.clock_timer.take() {
        h.state.handle.remove(t);
    }
    let dir = crate::harness::scratch().join(format!("click-asks-{interface}"));
    std::fs::create_dir_all(&dir).expect("the desktop folder");
    std::fs::write(dir.join("a.txt"), "a").expect("a desktop file");
    crate::desktopview::create(&mut h.state, dir, Default::default(), None);
    h.state.rescan_desktop();
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "app", 300, 200);
    let (x, y) = first(&h).loc.into();
    h.state.move_to(a.id, x + 300, y + 100);
    h.dispatch();
    h.run_for(700);
    h.state.finish_window_anims();
    (h, c, a.id)
}

fn first(h: &Harness) -> Rectangle<i32, Logical> {
    (h.state.scene.outputs().iter())
        .find(|o| o.name() == "TEST-1")
        .and_then(reprisescene::output_rect)
        .expect("TEST-1's place")
}

/// A point on TEST-1 whose hit `want` takes.
fn find(h: &Harness, want: impl Fn(&State, &Hit) -> bool) -> (f64, f64) {
    let r = first(h);
    for y in (r.loc.y..r.loc.y + r.size.h).step_by(4) {
        for x in (r.loc.x..r.loc.x + r.size.w).step_by(4) {
            let p = (f64::from(x), f64::from(y));
            if want(&h.state, &h.state.scene_hit(p.into())) {
                return p;
            }
        }
    }
    panic!("no such target on TEST-1");
}

fn outputs(asked: &[(String, Ask)]) -> Vec<&str> {
    let mut on: Vec<&str> = (asked.iter())
        .filter(|(_, a)| !matches!(a, Ask::Pointer | Ask::Cursor))
        .map(|(o, _)| o.as_str())
        .collect();
    on.sort();
    on.dedup();
    on
}

/// Clicks what `want` finds and lets it settle: no output but TEST-1 is asked for a frame, and
/// TEST-1 is when `redraws`; otherwise a caret blink or a clock tick may still ask. `c` answers its
/// pings first: a client marked not responding shows on every bar.
fn click(
    h: &mut Harness,
    c: &mut TestClient,
    what: &str,
    button: u32,
    redraws: bool,
    want: impl Fn(&State, &Hit) -> bool,
) {
    h.roundtrip(c);
    let (x, y) = find(h, want);
    h.pointer_to(x, y);
    crate::backend::take_asks();
    h.button(button, true);
    h.button(button, false);
    h.run_for(400);
    asked_first(&format!("{what} at {x},{y}"), redraws);
}

/// The asks since the last call went to TEST-1 alone, and to it when `redraws`.
fn asked_first(what: &str, redraws: bool) {
    let asked = crate::backend::take_asks();
    let on = outputs(&asked);
    assert!(
        on.iter().all(|&o| o == "TEST-1"),
        "{what} asks only TEST-1: {asked:?}"
    );
    assert!(
        !redraws || on.contains(&"TEST-1"),
        "{what} asks TEST-1: {asked:?}"
    );
}

/// An open menu's row whose item `want` takes.
fn row(want: impl Fn(&str, bool) -> bool) -> impl Fn(&State, &Hit) -> bool {
    move |s, hit| match hit {
        Hit::Menu {
            depth,
            row: Some(r),
        } => matches!(
            s.menus.get(*depth).and_then(|m| m.items.get(*r)),
            Some(reprisekit::controls::menu::MenuItem::Entry { label, checked, .. }) if want(label, *checked)
        ),
        _ => false,
    }
}

fn hit(want: impl Fn(&Hit) -> bool) -> impl Fn(&State, &Hit) -> bool {
    move |_, h| want(h)
}

fn bar(want: impl Fn(&TaskbarHit) -> bool) -> impl Fn(&State, &Hit) -> bool {
    move |_, h| matches!(h, Hit::Taskbar { hit, .. } if want(hit))
}

#[test]
fn a_click_on_each_kind_of_target_asks_only_the_output_it_lies_on_in_classic() {
    clicks_ask_only_their_output("classic");
}

#[test]
fn a_click_on_each_kind_of_target_asks_only_the_output_it_lies_on_in_blue() {
    clicks_ask_only_their_output("blue");
}

#[test]
fn a_click_on_each_kind_of_target_asks_only_the_output_it_lies_on_in_glass() {
    clicks_ask_only_their_output("glass");
}

/// Every bar lists every window, so a focus change rightly redraws TEST-2's bar: focus moves only
/// between the clicks.
fn clicks_ask_only_their_output(interface: &str) {
    use crate::dialog::DialogHit;
    use reprisekit::startpanel::Spot;
    let (mut h, mut c, a) = on_first_of_two(interface);
    let frame = |part: FrameHit| {
        hit(move |h| {
            *h == Hit::Frame {
                window: a,
                hit: part,
            }
        })
    };
    click(
        &mut h,
        &mut c,
        "the caption",
        LEFT,
        false,
        frame(FrameHit::Title),
    );
    let client = hit(|h| {
        matches!(
            h,
            Hit::Surface {
                window: Some(_),
                ..
            }
        )
    });
    click(&mut h, &mut c, "the client", LEFT, false, client);
    let max = frame(FrameHit::Button(CaptionButton::Maximize));
    click(&mut h, &mut c, "Maximize", LEFT, true, max);
    click(
        &mut h,
        &mut c,
        "the window menu",
        BTN_RIGHT,
        true,
        frame(FrameHit::Title),
    );
    click(
        &mut h,
        &mut c,
        "its Restore row",
        LEFT,
        true,
        row(|l, _| l == "Restore"),
    );
    let task = bar(|t| matches!(t, TaskbarHit::Task(_)));
    click(
        &mut h,
        &mut c,
        "a task button's menu",
        BTN_RIGHT,
        true,
        task,
    );
    h.state.close_menu();

    h.state.focus_desktop();
    h.run_for(400);
    let icon = hit(|h| matches!(h, Hit::Desktop { index: Some(_) }));
    let desktop = hit(|h| *h == Hit::Desktop { index: None });
    click(&mut h, &mut c, "a desktop icon", LEFT, true, &icon);
    click(&mut h, &mut c, "the empty desktop", LEFT, true, &desktop);
    click(&mut h, &mut c, "the icon's menu", BTN_RIGHT, true, &icon);
    click(
        &mut h,
        &mut c,
        "its Rename row",
        LEFT,
        true,
        row(|l, _| l == "Rename"),
    );
    click(
        &mut h,
        &mut c,
        "the desktop menu",
        BTN_RIGHT,
        true,
        &desktop,
    );
    click(
        &mut h,
        &mut c,
        "its Refresh row",
        LEFT,
        true,
        row(|l, _| l == "Refresh"),
    );

    click(
        &mut h,
        &mut c,
        "Start",
        LEFT,
        true,
        bar(|t| *t == TaskbarHit::Start),
    );
    let programs = row(|l, _| l.contains("Programs"));
    let all = |s: &State, h: &Hit| {
        *h == Hit::StartPanel {
            spot: Some(Spot::AllPrograms),
        } || programs(s, h)
    };
    click(&mut h, &mut c, "All Programs", LEFT, true, all);
    let tray = bar(|t| matches!(t, TaskbarHit::Tray(_)));
    click(&mut h, &mut c, "the layout cell", LEFT, true, tray);
    click(
        &mut h,
        &mut c,
        "its checked row",
        LEFT,
        true,
        row(|_, checked| checked),
    );
    // Before the calendar: a dialog that takes the keyboard closes it.
    h.state.open_dialog(crate::dialog::Dialog::run(&[]));
    h.run_for(400);
    click(
        &mut h,
        &mut c,
        "the clock",
        LEFT,
        true,
        bar(|t| *t == TaskbarHit::Clock),
    );
    let next = hit(|h| {
        *h == Hit::Calendar {
            hit: reprisekit::controls::calendar::PopupHit::Next,
        }
    });
    click(
        &mut h,
        &mut c,
        "the calendar's next month",
        LEFT,
        true,
        next,
    );

    let sheet = hit(|h| matches!(h, Hit::Dialog { button: None, .. }));
    click(
        &mut h,
        &mut c,
        "a sheet, closing the calendar",
        LEFT,
        true,
        sheet,
    );
    let field = |h: &Hit| {
        matches!(
            h,
            Hit::Dialog {
                button: Some(DialogHit::Control(c)),
                ..
            } if matches!(c.part, reprisekit::controls::form::Part::Edit(_))
        )
    };
    click(
        &mut h,
        &mut c,
        "a sheet's focused field",
        LEFT,
        false,
        hit(field),
    );
    let button = |s: &State, h: &Hit| match h {
        Hit::Dialog {
            index,
            button: Some(DialogHit::Control(c)),
        } => (s.dialogs.views[*index].dialog.form())
            .is_some_and(|f| f.form.items[c.item].id.starts_with("btn")),
        _ => false,
    };
    let (x, y) = find(&h, button);
    h.pointer_to(x, y);
    crate::backend::take_asks();
    h.button(LEFT, true);
    asked_first("a press on a sheet's button", true);
}

#[test]
fn a_right_click_on_start_offers_the_programs_folder_and_start_menu_settings_in_every_look() {
    use reprisekit::controls::menu::MenuItem;
    for look in ["classic", "blue", "glass"] {
        let (mut h, mut c, _) = on_first_of_two(look);
        crate::spawn::record();
        click(
            &mut h,
            &mut c,
            "Start's menu",
            BTN_RIGHT,
            true,
            bar(|t| *t == TaskbarHit::Start),
        );
        assert!(h.state.start_panel.is_none(), "{look}: no Start menu");
        let labels: Vec<&str> = (h.state.menus.first().expect("a menu").items.iter())
            .filter_map(|i| match i {
                MenuItem::Entry { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(labels, ["Open", "Explore", "Properties"], "{look}");
        click(
            &mut h,
            &mut c,
            "Properties",
            LEFT,
            true,
            row(|l, _| l == "Properties"),
        );
        assert!(h.state.menus.is_empty(), "{look}: the menu closes");
        assert_eq!(crate::spawn::recorded(), ["reprise-settings"], "{look}");
    }
}

#[test]
fn a_program_started_from_starts_menu_takes_the_keyboard_from_the_window_clicked_before() {
    const PID: i32 = i32::MAX - 908;
    let (mut h, mut c, a) = on_first_of_two("classic");
    let w = h.state.win(a).expect("the window");
    let r = w.geom.client;
    let (x, y) = (w.x + r.x + r.width / 2, w.y + r.y + r.height / 2);
    h.click(f64::from(x), f64::from(y));
    h.roundtrip(&mut c);
    assert_eq!(h.state.focused, Some(a), "the click lands on the window");
    crate::spawn::record_as(PID);
    click(
        &mut h,
        &mut c,
        "Start's menu",
        BTN_RIGHT,
        true,
        bar(|t| *t == TaskbarHit::Start),
    );
    click(
        &mut h,
        &mut c,
        "Properties",
        LEFT,
        true,
        row(|l, _| l == "Properties"),
    );
    assert_eq!(crate::spawn::recorded(), ["reprise-settings"]);
    let mut settings = h.connect_as(PID);
    let new = h.map_toplevel(&mut settings, "test.settings", 300, 200);
    assert_eq!(h.state.focused, Some(new.id));
}

/// Super held and a left press on `window`'s content, dragged 60 px right: how far the frame went
/// and the buttons the client heard.
fn super_drag(h: &mut Harness, c: &mut TestClient, window: WindowId) -> (i32, Vec<(u32, bool)>) {
    const KEY_LEFTMETA: u32 = 125;
    let w = h.state.win(window).expect("the window");
    let (r, from) = (w.geom.client, w.frame_rect().x);
    let (x, y) = (w.x + r.x + r.width / 2, w.y + r.y + r.height / 2);
    h.pointer_to(f64::from(x), f64::from(y));
    h.roundtrip(c);
    c.side.buttons.clear();
    h.key(KEY_LEFTMETA, true);
    h.button(LEFT, true);
    h.pointer_to(f64::from(x + 60), f64::from(y));
    h.state.settle_moves();
    h.button(LEFT, false);
    h.key(KEY_LEFTMETA, false);
    h.roundtrip(c);
    let to = h.state.win(window).expect("the window").frame_rect().x;
    (to - from, std::mem::take(&mut c.side.buttons))
}

fn one_window() -> (Harness, TestClient, crate::harness::Toplevel) {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.state.move_to(t.id, 100, 100);
    h.dispatch();
    (h, c, t)
}

#[test]
fn super_drag_moves_a_window_whatever_the_lock_keys_are() {
    const KEY_CAPSLOCK: u32 = 58;
    const KEY_NUMLOCK: u32 = 69;
    for lock in [None, Some(KEY_NUMLOCK), Some(KEY_CAPSLOCK)] {
        let (mut h, mut c, t) = one_window();
        if let Some(code) = lock {
            h.key(code, true);
            h.key(code, false);
            let m = h.state.seat.get_keyboard().unwrap().modifier_state();
            assert!(m.num_lock || m.caps_lock, "the lock is on");
        }
        assert_eq!(super_drag(&mut h, &mut c, t.id), (60, vec![]), "{lock:?}");
    }
}

#[test]
fn super_drag_goes_to_a_focused_program_that_took_the_shortcuts() {
    let (mut h, mut c, t) = one_window();
    let _inhibitor = c.inhibit_shortcuts(t);
    h.roundtrip(&mut c);
    assert!(h.state.key_input.inhibit.active());
    let heard = vec![(LEFT, true), (LEFT, false)];
    assert_eq!(super_drag(&mut h, &mut c, t.id), (0, heard));

    let other = h.map_toplevel(&mut c, "test.other", 100, 100);
    h.state.move_to(other.id, 600, 400);
    h.dispatch();
    assert_eq!(h.state.focused, Some(other.id));
    assert_eq!(
        super_drag(&mut h, &mut c, t.id),
        (60, vec![]),
        "without the keyboard it heard no Super, so the drag moves it"
    );
}

#[test]
fn a_program_starts_no_resize_of_its_maximized_or_full_screen_window() {
    use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;
    let (mut h, mut c, t) = one_window();
    let seat = c.seat().clone();
    let asks = |h: &mut Harness, c: &mut TestClient| {
        h.pointer_to(250.0, 250.0);
        c.side.buttons.clear();
        h.button(LEFT, true);
        h.roundtrip(c);
        assert_eq!(c.side.buttons, [(LEFT, true)], "the window heard the press");
        let serial = c.side.button_serial;
        (c.side.shells[t.shell].toplevel).resize(&seat, serial, ResizeEdge::Right);
        h.roundtrip(c);
        let started = h.state.interaction;
        h.button(LEFT, false);
        started
    };
    let started = asks(&mut h, &mut c);
    assert!(matches!(started, Interaction::Resize { .. }), "{started:?}");
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    assert_eq!(asks(&mut h, &mut c), Interaction::Idle, "maximized");
    h.state.set_maximized(t.id, false);
    h.state.set_fullscreen(t.id, true);
    h.roundtrip(&mut c);
    assert_eq!(asks(&mut h, &mut c), Interaction::Idle, "full screen");
}

/// Asks for the window menu of `t` at surface point `at` on the last press `c` heard.
fn ask_window_menu(h: &mut Harness, c: &mut TestClient, t: usize, serial: u32, at: (i32, i32)) {
    let seat = c.seat().clone();
    (c.side.shells[t].toplevel).show_window_menu(&seat, serial, at.0, at.1);
    h.roundtrip(c);
}

/// The window whose menu is open.
fn window_menu(h: &Harness) -> Option<WindowId> {
    match h.state.menu_root() {
        Some(MenuRoot::Window(w)) => Some(w),
        _ => None,
    }
}

#[test]
fn a_program_with_its_own_title_bar_gets_the_window_menu_at_its_right_click() {
    let (mut h, mut c, t) = one_window();
    // A shadow of 20 px around the window, drawn by the program.
    c.side.shells[t.shell]
        .xdg
        .set_window_geometry(20, 20, 160, 160);
    c.side.shells[t.shell].surface.commit();
    h.roundtrip(&mut c);
    h.dispatch();
    let (sx, sy) = h.state.win(t.id).expect("the window").surface_origin();
    let (x, y) = (sx + 60, sy + 40);
    h.pointer_to(f64::from(x), f64::from(y));
    h.button(BTN_RIGHT, true);
    h.roundtrip(&mut c);
    let serial = c.side.button_serial;
    ask_window_menu(&mut h, &mut c, t.shell, serial, (60, 40));
    assert_eq!(window_menu(&h), Some(t.id));
    let m = &h.state.menus[0];
    assert_eq!((m.x, m.y), (x, y), "the menu opens at the point");
    h.button(BTN_RIGHT, false);
    h.roundtrip(&mut c);
    assert_eq!(
        window_menu(&h),
        Some(t.id),
        "the held button's release leaves it open"
    );
    assert_eq!(h.state.windows.len(), 1);

    h.state.close_menu();
    ask_window_menu(&mut h, &mut c, t.shell, serial, (-500, i32::MAX));
    let f = h.state.win(t.id).expect("the window").frame_rect();
    let m = &h.state.menus[0];
    assert_eq!(
        (m.x, m.y),
        (f.x, f.bottom() - 1),
        "a point outside goes to the frame's edge"
    );
}

#[test]
fn a_program_gets_no_window_menu_on_an_old_press_or_under_a_prompt() {
    let (mut h, mut c, t) = one_window();
    let mut other = h.connect();
    let front = h.map_toplevel(&mut other, "test.front", 100, 100);
    h.state.move_to(front.id, 600, 400);
    h.dispatch();
    h.pointer_to(250.0, 250.0);
    h.button(BTN_RIGHT, true);
    h.button(BTN_RIGHT, false);
    h.roundtrip(&mut c);
    let serial = c.side.button_serial;
    let (x, y) = h.state.win(front.id).expect("the window").client_origin();
    h.click(f64::from(x + 50), f64::from(y + 50));
    h.roundtrip(&mut other);
    assert_eq!(h.state.focused, Some(front.id));
    ask_window_menu(&mut h, &mut c, t.shell, serial, (10, 10));
    assert_eq!(window_menu(&h), None, "another program was clicked since");

    let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
    let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
    assert_eq!(h.state.focused, Some(prompt.id), "the prompt has it");
    let serial = other.side.button_serial;
    ask_window_menu(&mut h, &mut other, front.shell, serial, (10, 10));
    assert_eq!(window_menu(&h), None, "a prompt keeps the keyboard");
}

#[test]
fn a_program_that_answers_a_right_click_late_gets_no_window_menu_it_cannot_show() {
    let (mut h, mut c, t) = one_window();
    h.pointer_to(250.0, 250.0);
    h.button(BTN_RIGHT, true);
    h.button(BTN_RIGHT, false);
    h.roundtrip(&mut c);
    let serial = c.side.button_serial;
    h.state.open_overview();
    ask_window_menu(&mut h, &mut c, t.shell, serial, (10, 10));
    assert_eq!(window_menu(&h), None, "the overview covers the window");
    assert!(crate::popups::Popup::Overview.is_open(&h.state));
    h.state.close_overview();

    h.state.set_minimized(t.id, true);
    ask_window_menu(&mut h, &mut c, t.shell, serial, (10, 10));
    assert_eq!(window_menu(&h), None, "the window is minimized");
    assert!(h.state.win(t.id).expect("the window").minimized);

    h.state.set_minimized(t.id, false);
    ask_window_menu(&mut h, &mut c, t.shell, serial, (10, 10));
    assert_eq!(window_menu(&h), Some(t.id), "shown again, it gets the menu");
}

#[test]
fn a_window_under_its_modal_dialog_gets_the_dialog_in_place_of_its_menu() {
    let (mut h, mut c, t) = one_window();
    let dialog = h.map_modal_of(&mut c, "test.dialog", Some(t), (100, 60));
    h.state.move_to(dialog.id, 600, 400);
    h.dispatch();
    h.pointer_to(250.0, 250.0);
    h.button(BTN_RIGHT, true);
    h.button(BTN_RIGHT, false);
    h.roundtrip(&mut c);
    let serial = c.side.button_serial;
    ask_window_menu(&mut h, &mut c, t.shell, serial, (10, 10));
    assert_eq!(window_menu(&h), None);
    assert_eq!(h.state.focused, Some(dialog.id));
}

#[test]
fn a_press_no_program_hears_closes_the_focused_windows_lists_without_a_grab() {
    use reprisekit::classic::frame::FrameHit;
    const KEY_LEFTMETA: u32 = 125;
    let (mut h, mut c, t) = one_window();
    let window = c.side.shells[t.shell].surface.clone();
    let tooltip = h.map_popup_ungrabbed(&mut c, t, (30, 10));
    c.take_no_input(&tooltip);
    let list = h.map_popup_ungrabbed(&mut c, t, (100, 80));
    h.click_into(&mut c, t);
    assert!(
        c.side.popups_done.is_empty(),
        "the program hears a press on itself"
    );
    c.hide_popup(&list);

    let frame = |want: fn(&FrameHit) -> bool| {
        find(
            &h,
            hit(move |x| matches!(x, Hit::Frame { hit, .. } if want(hit))),
        )
    };
    let title = frame(|f| *f == FrameHit::Title);
    let border = frame(|f| matches!(f, FrameHit::Resize(_)));
    let bar = find(&h, bar(|b| *b == TaskbarHit::Nothing));
    let w = h.state.win(t.id).expect("the window");
    let r = w.geom.client;
    let inside = (
        f64::from(w.x + r.x + r.width / 2),
        f64::from(w.y + r.y + r.height / 2),
    );
    let presses = [
        ("the title bar", title, false),
        ("the border", border, false),
        ("the taskbar", bar, false),
        ("a Super+drag", inside, true),
    ];
    for (what, (x, y), logo) in presses {
        let list = h.map_popup_ungrabbed(&mut c, t, (100, 80));
        c.side.popups_done.clear();
        c.side.buttons.clear();
        h.pointer_to(x, y);
        if logo {
            h.key(KEY_LEFTMETA, true);
        }
        h.button(LEFT, true);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.popups_done,
            std::slice::from_ref(&list.popup),
            "{what}"
        );
        assert_eq!(c.side.buttons, [], "{what}");
        assert_eq!(c.side.keyboard_focus.as_ref(), Some(&window), "{what}");
        h.button(LEFT, false);
        if logo {
            h.key(KEY_LEFTMETA, false);
        }
        c.hide_popup(&list);
        h.roundtrip(&mut c);
    }
}
