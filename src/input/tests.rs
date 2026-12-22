use super::button::{DesktopLeft, caption_double, desktop_left, press_closes_start_panel};
use super::move_resize::{resize_rect, top_below_top_bar};
use super::*;
use crate::window::SizeLimits;
use reprisekit::pointer::DoubleClick;

#[test]
fn a_named_cursor_change_asks_only_the_outputs_showing_the_cursor() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let b = h.output("TEST-2", 1024, 768);
    let b_at = reprisescene::output_rect(&b).expect("TEST-2's place").loc;
    h.pointer_to(f64::from(b_at.x + 100), f64::from(b_at.y + 100));
    h.state.zoom(crate::magnifier::ZoomStep::In);
    crate::backend::take_asks();
    h.state.set_cursor("move");
    assert_eq!(
        crate::backend::take_asks(),
        vec![("TEST-2".to_string(), crate::backend::Ask::Cursor)],
        "only the zoomed TEST-2 follows the cursor; no output has drawn it yet"
    );
}

#[test]
fn caption_presses_pair_on_one_part_within_the_configured_time_and_slop() {
    let m = reprisekit::theme::Metrics {
        double_click_ms: 900,
        ..Default::default()
    };
    let w = WindowId::next();
    let mut clicks = DoubleClick::default();
    let mut press =
        |hit, button, x, time| caption_double(&mut clicks, w, hit, button, m.click(x, 10, time));
    assert!(!press(FrameHit::Title, BTN_LEFT, 100, 1000));
    assert!(press(FrameHit::Title, BTN_LEFT, 104, 1800), "800 ms, 4 px");
    assert!(!press(FrameHit::Title, BTN_LEFT, 100, 3000));
    assert!(!press(FrameHit::Icon, BTN_LEFT, 100, 3100), "another part");
    assert!(!press(FrameHit::Icon, BTN_RIGHT, 100, 3200));
    assert!(
        !press(FrameHit::Icon, BTN_LEFT, 100, 3300),
        "a right press between"
    );
    assert!(
        press(FrameHit::Icon, BTN_LEFT, 100, 3400),
        "the icon pairs too"
    );
    assert!(!press(FrameHit::Title, BTN_LEFT, 100, 5000));
    assert!(!press(FrameHit::Title, BTN_LEFT, 105, 5100), "5 px off");
}

#[test]
fn a_cancel_on_another_window_keeps_the_caption_click_pairing() {
    let m = reprisekit::theme::Metrics::default();
    let (w, other) = (WindowId::next(), WindowId::next());
    let mut clicks = DoubleClick::default();
    caption_double(
        &mut clicks,
        w,
        FrameHit::Title,
        BTN_LEFT,
        m.click(100, 10, 1000),
    );
    caption_cancelled(&mut clicks, other);
    assert!(
        caption_double(
            &mut clicks,
            w,
            FrameHit::Title,
            BTN_LEFT,
            m.click(100, 10, 1100)
        ),
        "another window's cancel leaves the first click"
    );
    caption_double(
        &mut clicks,
        w,
        FrameHit::Title,
        BTN_LEFT,
        m.click(100, 10, 3000),
    );
    caption_cancelled(&mut clicks, w);
    assert!(
        !caption_double(
            &mut clicks,
            w,
            FrameHit::Title,
            BTN_LEFT,
            m.click(100, 10, 3100)
        ),
        "its own window's cancel forgets it"
    );
}

#[test]
fn a_drop_restores_to_the_rect_from_before_the_drag() {
    // Grabbed far right and dropped at the left edge: the frame at
    // the release starts at -700.
    let found = Rect::new(400, 300, 800, 600);
    let free = MoveStart {
        rect: found,
        maximized: false,
        restore: None,
        free: true,
    };
    assert_eq!(free.restore_rect(None), found, "the rect the drag found");
    let pre_snap = Rect::new(100, 120, 640, 480);
    assert_eq!(
        free.restore_rect(Some(pre_snap)),
        pre_snap,
        "the size from before the snap"
    );
    let maximized = MoveStart {
        rect: Rect::new(0, 0, 1920, 1032),
        maximized: true,
        restore: Some(pre_snap),
        free: false,
    };
    assert_eq!(
        maximized.restore_rect(None),
        pre_snap,
        "the rect a restore from maximized went to"
    );
}

#[test]
fn a_second_press_ends_every_gesture_a_button_holds() {
    let scene = crate::compositor::DeskScene::new();
    let bar = scene.root();
    let held = [
        Interaction::ArrowPress { bar },
        Interaction::QuickPress {
            bar,
            index: 0,
            p0: (0.0, 0.0),
            grab: (0, 0),
            dragging: false,
        },
        Interaction::TaskPress {
            bar,
            key: crate::taskbar::TaskKey::Window(WindowId::next()),
            along0: 0.0,
            grab: 0,
            dragging: false,
            listed: false,
        },
        Interaction::Band {
            bar,
            band: crate::taskbar::Band::Tasks,
            dx: 0,
        },
        Interaction::NotifyPress,
        Interaction::PreviewPress,
        Interaction::DialogPress,
        Interaction::Marquee,
        Interaction::Stir,
        Interaction::DisplaysSlide,
        Interaction::PanelBar,
        Interaction::BarSize { bar, grab: 0 },
        Interaction::Drag {
            x0: 0.0,
            y0: 0.0,
            started: false,
        },
        Interaction::Resize {
            window: WindowId::next(),
            edges: Edges::LEFT,
            start: Rect::new(0, 0, 10, 10),
            cx: 0.0,
            cy: 0.0,
            keyboard: None,
            owed: None,
        },
    ];
    for i in held {
        assert!(i.ends_on_press(), "{i:?} ends");
    }
    let keyboard = Interaction::Resize {
        window: WindowId::next(),
        edges: Edges::NONE,
        start: Rect::new(0, 0, 10, 10),
        cx: 0.0,
        cy: 0.0,
        keyboard: Some(Rect::new(0, 0, 10, 10)),
        owed: None,
    };
    assert!(
        !keyboard.ends_on_press(),
        "a window-menu size commits on a press"
    );
    assert!(!Interaction::Idle.ends_on_press());
}

#[test]
fn fluid_press_on_empty_desktop_stirs_not_marquee() {
    assert_eq!(desktop_left(true, None, false), DesktopLeft::Stir);
}

#[test]
fn fluid_double_click_on_empty_desktop_clears() {
    assert_eq!(desktop_left(true, None, true), DesktopLeft::Clear);
}

#[test]
fn fluid_press_on_icon_selects_as_before() {
    assert_eq!(desktop_left(true, Some(2), false), DesktopLeft::Icon);
    assert_eq!(desktop_left(true, Some(2), true), DesktopLeft::Icon);
}

#[test]
fn a_press_where_no_fluid_takes_the_stir_marquees() {
    assert_eq!(desktop_left(false, None, false), DesktopLeft::Marquee);
    assert_eq!(desktop_left(false, None, true), DesktopLeft::Marquee);
    assert_eq!(desktop_left(false, Some(0), false), DesktopLeft::Icon);
}

#[test]
fn the_pointer_stays_on_the_outputs() {
    let area = Rectangle::new((0, 0).into(), (1920, 1080).into());
    assert_eq!(clamp_to((-5.0, 20.0).into(), area), (0.0, 20.0).into());
    assert_eq!(
        clamp_to((5000.0, 5000.0).into(), area),
        (1919.0, 1079.0).into()
    );
    assert_eq!(clamp_to((10.5, 7.25).into(), area), (10.5, 7.25).into());
}

#[test]
fn a_press_on_a_popup_keeps_the_start_panel_and_one_on_neither_closes_it() {
    assert!(!press_closes_start_panel(&Hit::Menu {
        depth: 0,
        row: Some(1)
    }));
    assert!(!press_closes_start_panel(&Hit::StartPanel { spot: None }));
    assert!(press_closes_start_panel(&Hit::Nothing));
    assert!(press_closes_start_panel(&Hit::Desktop { index: None }));
}

use crate::theme::Metrics;

fn frame_pad(m: &Metrics) -> (i32, i32) {
    (2 * m.frame_width, 2 * m.frame_width + m.caption_height)
}

#[test]
fn resize_rect_left_edge_reanchors_at_max_width() {
    let m = Metrics::default();
    let start = Rect::new(100, 50, 208, 126);
    let limits = SizeLimits {
        min: (1, 1),
        max: (Some(150), None),
    };
    let r = resize_rect(start, Edges::LEFT, -50, 0, limits, frame_pad(&m));
    assert_eq!(r.right(), start.right());
    assert_eq!(r.width, 150 + 2 * m.frame_width);
}

#[test]
fn resize_rect_top_edge_reanchors_at_max_height() {
    let m = Metrics::default();
    let start = Rect::new(100, 50, 208, 126);
    let limits = SizeLimits {
        min: (1, 1),
        max: (None, Some(80)),
    };
    let r = resize_rect(start, Edges::TOP, 0, -80, limits, frame_pad(&m));
    assert_eq!(r.bottom(), start.bottom());
    assert_eq!(r.height, 80 + 2 * m.frame_width + m.caption_height);
}

#[test]
fn a_top_edge_drag_stops_at_a_top_bars_foot() {
    use reprisekit::taskbar::Edge;
    let out = Rect::new(0, 0, 800, 600);
    let top = crate::barplace::place(out, Edge::Top, 30);
    let r = Rect::new(100, 10, 200, 190);
    assert_eq!(
        top_below_top_bar(r, Edges::TOP | Edges::LEFT, &top),
        Rect::new(100, 30, 200, 170)
    );
    let low = Rect::new(100, 40, 200, 160);
    assert_eq!(top_below_top_bar(low, Edges::TOP, &top), low);
    assert_eq!(top_below_top_bar(r, Edges::BOTTOM, &top), r);
    let bottom = crate::barplace::place(out, Edge::Bottom, 30);
    assert_eq!(top_below_top_bar(r, Edges::TOP, &bottom), r);
}

#[test]
fn is_resize_of_only_matches_its_own_window() {
    let a = WindowId::next();
    let b = WindowId::next();
    let r = Interaction::Resize {
        window: a,
        edges: Edges::LEFT,
        start: Rect::new(0, 0, 10, 10),
        cx: 0.0,
        cy: 0.0,
        keyboard: None,
        owed: None,
    };
    assert!(r.is_resize_of(a));
    assert!(!r.is_resize_of(b));
    assert!(!Interaction::Idle.is_resize_of(a));
    assert!(
        !Interaction::Move {
            window: a,
            dx: 0.0,
            dy: 0.0,
            origin: None,
            was_snapped: None,
            start: MoveStart::default(),
            press: (0.0, 0.0),
            snap: None,
            armed: false,
            grabbed: None,
            bar: false,
            caption: false,
        }
        .is_resize_of(a)
    );
    assert!(
        !Interaction::PressButton {
            window: a,
            button: CaptionButton::Close
        }
        .is_resize_of(a)
    );
}

#[test]
fn resize_rect_takes_client_limits_at_i32_max() {
    let m = Metrics::default();
    let start = Rect::new(100, 50, 208, 126);
    let pad = frame_pad(&m);
    let limits = crate::window::client_limits((i32::MAX, i32::MAX, i32::MAX, i32::MAX));
    let r = resize_rect(start, Edges::LEFT, 10, 0, limits, pad);
    assert_eq!(r.width, 32767 + pad.0);
    assert_eq!(r.right(), start.right());
}

#[test]
fn resize_rect_right_edge_min_width_keeps_x() {
    let m = Metrics::default();
    let start = Rect::new(100, 50, 208, 126);
    let limits = SizeLimits {
        min: (300, 1),
        max: (None, None),
    };
    let r = resize_rect(start, Edges::RIGHT, -100, 0, limits, frame_pad(&m));
    assert_eq!(r.x, start.x);
    assert_eq!(r.width, 300 + 2 * m.frame_width);
}

/// A Classic window on TEST-1 of two outputs with its close button held down; the asks made so
/// far are taken.
fn held_close() -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    WindowId,
) {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let w = h.state.win(t.id).expect("the window");
    let b = w.geom.button_rect(CaptionButton::Close);
    let (x, y) = (w.x + b.x + b.width / 2, w.y + b.y + b.height / 2);
    h.pointer_to(f64::from(x), f64::from(y));
    h.button(crate::harness::LEFT, true);
    assert!(matches!(
        h.state.interaction,
        Interaction::PressButton {
            button: CaptionButton::Close,
            ..
        }
    ));
    h.settle_animations();
    crate::backend::take_asks();
    (h, c, t.id)
}

fn scene_asks(asked: &[(String, crate::backend::Ask)]) -> Vec<&str> {
    (asked.iter())
        .filter(|(_, a)| *a == crate::backend::Ask::Scene)
        .map(|(o, _)| o.as_str())
        .collect()
}

#[test]
fn a_held_caption_button_left_by_the_pointer_asks_its_output_for_a_frame() {
    let (mut h, _c, w) = held_close();
    let r = h.state.win(w).expect("the window").frame_rect();
    h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    assert_eq!(h.state.win(w).and_then(|w| w.pressed), None);
    let asked = crate::backend::take_asks();
    assert_eq!(scene_asks(&asked), ["TEST-1"], "{asked:?}");
}

#[test]
fn a_cancelled_caption_press_asks_its_output_for_a_frame() {
    let (mut h, _c, w) = held_close();
    h.state.cancel_interaction();
    assert_eq!(h.state.win(w).and_then(|w| w.pressed), None);
    let asked = crate::backend::take_asks();
    assert_eq!(scene_asks(&asked), ["TEST-1"], "{asked:?}");
}

#[test]
fn a_session_pause_or_the_lock_lets_go_of_the_mouse_keys_button_and_a_pause_stops_the_glide() {
    const KP0: u32 = 82;
    const KP6: u32 = 77;
    let stops = [
        ("lock", crate::lockview::engage as fn(&mut State)),
        ("session pause", crate::backend::pause_session),
    ];
    for (name, stop) in stops {
        let mut config = crate::config::Config::default();
        config.accessibility.mouse_keys = true;
        config.accessibility.mouse_keys_num_lock = false;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h.state.mousekeys_configured();
        h.pointer_to(500.0, 400.0);
        h.key(KP0, true);
        h.key(KP0, false);
        assert!(
            h.state.key_input.mouse_keys.model.held().is_some(),
            "{name}"
        );
        h.key(KP6, true);
        stop(&mut h.state);
        assert_eq!(h.state.key_input.mouse_keys.model.held(), None, "{name}");
        if name == "session pause" {
            let at = h.state.pointer_location();
            h.run_for(600);
            assert_eq!(h.state.pointer_location(), at, "the glide stops");
        }
    }
}

#[test]
fn letting_go_of_every_button_ends_the_held_move_and_tells_the_client() {
    let stops = [
        ("lock", crate::lockview::engage as fn(&mut State)),
        ("session pause", crate::backend::pause_session),
    ];
    for (name, stop) in stops {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let w = h.state.win(t.id).expect("the window");
        let (cap, x, y) = (w.geom.caption, w.x, w.y);
        h.pointer_to(
            f64::from(x + cap.x + cap.width / 2),
            f64::from(y + cap.y + cap.height / 2),
        );
        h.button(BTN_LEFT, true);
        assert!(matches!(h.state.interaction, Interaction::Move { .. }));
        stop(&mut h.state);
        assert_eq!(h.state.interaction, Interaction::Idle, "{name}");
        assert_eq!(h.state.buttons_down, 0, "{name}");

        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let w = h.state.win(t.id).expect("the window");
        let (client, x, y) = (w.geom.client, w.x, w.y);
        h.pointer_to(
            f64::from(x + client.x + client.width / 2),
            f64::from(y + client.y + client.height / 2),
        );
        h.button(BTN_LEFT, true);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, [(BTN_LEFT, true)]);
        stop(&mut h.state);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.buttons,
            [(BTN_LEFT, true), (BTN_LEFT, false)],
            "{name} tells the client"
        );
        assert_eq!(h.state.buttons_down, 0, "{name}");
    }
}

fn asked_outputs() -> Vec<String> {
    let mut on: Vec<String> = (crate::backend::take_asks().into_iter())
        .filter(|(_, a)| *a == crate::backend::Ask::Scene)
        .map(|(o, _)| o)
        .collect();
    on.sort();
    on.dedup();
    on
}

fn two_outputs(config: crate::config::Config) -> crate::harness::Harness {
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    h
}

/// Glass, whose taskbars combine one app's windows into one button: a focus change between two
/// windows of one app redraws no bar.
fn glass(extra: &str) -> crate::config::Config {
    crate::config::Config::parse(&format!("[appearance]\ninterface = \"glass\"\n{extra}"))
        .expect("config")
}

fn centre(h: &crate::harness::Harness, w: WindowId) -> (f64, f64) {
    let r = h.state.win(w).expect("the window").frame_rect();
    (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2))
}

#[test]
fn a_click_on_a_window_asks_only_the_outputs_it_changes() {
    let mut h = two_outputs(glass(""));
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "app", 300, 200);
    let b = h.map_toplevel(&mut c, "app", 300, 200);
    h.state.move_to(a.id, 50, 50);
    h.state.move_to(b.id, 500, 50);
    h.dispatch();
    let (x, y) = centre(&h, a.id);
    h.pointer_to(x, y);
    // Let the bars' slide-in of the new buttons finish.
    h.run_for(600);
    h.state.finish_window_anims();
    crate::backend::take_asks();
    h.click(x, y);
    assert_eq!(h.state.focused, Some(a.id), "the click focuses a");
    assert_eq!(asked_outputs(), ["TEST-1"], "both windows lie on TEST-1");
    h.click(x, y);
    assert!(
        asked_outputs().iter().all(|o| o == "TEST-1"),
        "a click on the focused window asks no other output"
    );
    h.state.move_to(b.id, 1200, 50);
    h.dispatch();
    let (x, y) = centre(&h, b.id);
    h.pointer_to(x, y);
    h.run_for(600);
    crate::backend::take_asks();
    h.click(x, y);
    assert_eq!(h.state.focused, Some(b.id));
    assert_eq!(
        asked_outputs(),
        ["TEST-1", "TEST-2"],
        "a goes inactive on TEST-1, b comes up on TEST-2"
    );
}

#[test]
fn a_focus_change_asks_the_outputs_of_the_shades_it_moves() {
    for dim in [0, 20] {
        let mut h = two_outputs(glass(&format!(
            "[windows]\ndim_inactive = {dim}\n[effects]\nwindow_animation = false\n"
        )));
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "app", 300, 200);
        let b = h.map_toplevel(&mut c, "app", 300, 200);
        let d = h.map_dialog(&mut c, "app", Some(b), "", (120, 80));
        h.state.move_to(a.id, 50, 50);
        h.state.move_to(b.id, 500, 50);
        h.state.move_to(d.id, 1200, 50);
        h.state.focus_window(b.id);
        h.run_for(600);
        crate::backend::take_asks();
        h.state.focus_window(a.id);
        let win = h.state.win(d.id).expect("the dialog");
        assert_eq!(
            h.state.scene.enabled(win.dim),
            dim > 0,
            "b's dialog shades at once"
        );
        let want: &[&str] = if dim > 0 {
            &["TEST-1", "TEST-2"]
        } else {
            &["TEST-1"]
        };
        assert_eq!(asked_outputs(), want, "the dialog lies on TEST-2");
        h.state.focus_window(a.id);
        assert_eq!(asked_outputs(), Vec::<String>::new(), "a stays focused");
    }
}

/// A caption press and release on TEST-1 under `fast_drag` glass, TEST-2 at `two_scale`: the
/// outputs each asks a frame of.
fn caption_drag_asks(two_scale: f64) -> (Vec<String>, Vec<String>) {
    let config = glass("");
    assert!(config.glass.fast_drag);
    let mut h = two_outputs(config);
    let two = h.state.scene.outputs()[1].clone();
    let scale = smithay::output::Scale::Fractional(two_scale);
    two.change_current_state(None, None, Some(scale), None);
    h.state.update_layout();
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    h.state.move_to(a.id, 50, 50);
    h.run_for(600);
    let r = h.state.win(a.id).expect("a").frame_rect();
    h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + 10));
    crate::backend::take_asks();
    h.button(crate::harness::LEFT, true);
    assert!(
        matches!(h.state.interaction, Interaction::Move { .. }),
        "the caption press holds a move"
    );
    let press = asked_outputs();
    h.button(crate::harness::LEFT, false);
    (press, asked_outputs())
}

#[test]
fn a_caption_drag_under_fast_drag_glass_asks_an_output_at_scale_1_for_its_coarse_blur() {
    let (press, release) = caption_drag_asks(1.0);
    assert_eq!(
        press,
        ["TEST-1", "TEST-2"],
        "TEST-2 at scale 1 blurs coarse"
    );
    assert_eq!(release, ["TEST-1", "TEST-2"], "and full again");
}

#[test]
fn a_caption_drag_asks_no_frame_of_an_output_whose_full_blur_is_already_coarse() {
    let (press, release) = caption_drag_asks(2.0);
    assert_eq!(press, ["TEST-1"], "TEST-2 at scale 2 blurs alike");
    assert_eq!(release, ["TEST-1"], "and on release");
}

#[test]
fn an_arrow_in_a_keyboard_move_asks_only_the_output_the_window_moves_on() {
    let mut h = two_outputs(crate::config::Config::default());
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    h.state.move_to(a.id, 100, 100);
    h.dispatch();
    h.state.begin_key_move(a.id);
    h.dispatch();
    let before = h.state.win(a.id).expect("a").frame_rect();
    h.settle_animations();
    crate::backend::take_asks();
    h.state.interaction_key(crate::keys::KEY_Right);
    h.dispatch();
    h.state.settle_moves();
    assert_ne!(
        h.state.win(a.id).expect("a").frame_rect(),
        before,
        "a moves"
    );
    assert_eq!(asked_outputs(), ["TEST-1"], "a lies on TEST-1");
}

#[test]
fn the_window_menu_spells_a_rebound_close_as_the_key_sheet_does() {
    let config = crate::config::Config::parse(
        "[[keybinds]]\nkeys = \"Alt+F4\"\naction = \"none\"\n\
         [[keybinds]]\nkeys = \"Super+q\"\naction = \"none\"\n\
         [[keybinds]]\nkeys = \"Shift+Super+Prior\"\naction = \"close\"\n",
    )
    .unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    h.state.open_window_menu(a.id, (100, 100), false);
    h.dispatch();
    let close = (h.state.menus[0].items.iter()).find_map(|i| match i {
        reprisekit::controls::menu::MenuItem::Entry {
            label,
            shortcut: Some(s),
            ..
        } if label.replace('&', "") == "Close" => Some(s.clone()),
        _ => None,
    });
    assert_eq!(close.as_deref(), Some("Super+Shift+Page Up"));
    let sheet = crate::keysheetview::sheet(&h.state.config.keybinds, &[]);
    assert!(
        (sheet.groups.iter().flat_map(|g| &g.rows)).any(|r| r.keys == "Super+Shift+Page Up"),
        "the key sheet lists Super+Shift+Page Up"
    );
}

/// Open `w`'s window menu at (`x`, `y`) and press and release the left button on row `label`.
fn click_window_menu_row(
    h: &mut crate::harness::Harness,
    w: WindowId,
    at: (i32, i32),
    label: &str,
) {
    h.state.open_window_menu(w, at, false);
    h.dispatch();
    let m = &h.state.menus[0];
    let row = (m.items.iter())
        .position(|i| {
            matches!(i, reprisekit::controls::menu::MenuItem::Entry { label: l, .. } if l.replace('&', "") == label)
        })
        .unwrap_or_else(|| panic!("the window menu has {label}"));
    let (x, y) = (0..768)
        .step_by(2)
        .flat_map(|y| {
            (0..1024)
                .step_by(2)
                .map(move |x| (f64::from(x), f64::from(y)))
        })
        .find(|&(x, y)| h.state.menu_row_at(0, x, y) == Some(row))
        .unwrap_or_else(|| panic!("{label} lies on TEST-1"));
    h.pointer_to(x, y);
    h.button(BTN_LEFT, true);
    h.button(BTN_LEFT, false);
}

#[test]
fn a_move_picked_from_the_window_menu_follows_the_pointer_until_the_next_click() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    h.state.move_to(a.id, 100, 100);
    h.dispatch();
    click_window_menu_row(&mut h, a.id, (500, 500), "Move");
    assert!(
        matches!(
            h.state.interaction,
            Interaction::Move {
                origin: Some(_),
                ..
            }
        ),
        "the move outlives the release that picked it: {:?}",
        h.state.interaction
    );
    let before = h.state.win(a.id).expect("a").frame_rect();
    let p = h.state.pointer_location();
    h.pointer_to(p.x + 80.0, p.y + 60.0);
    h.state.settle_moves();
    let moved = h.state.win(a.id).expect("a").frame_rect();
    assert_eq!(
        (moved.x - before.x, moved.y - before.y),
        (80, 60),
        "a follows the pointer"
    );
    h.button(BTN_LEFT, true);
    h.button(BTN_LEFT, false);
    h.state.settle_moves();
    assert_eq!(h.state.interaction, Interaction::Idle, "the click commits");
    assert_eq!(
        h.state.win(a.id).expect("a").frame_rect(),
        moved,
        "a stays where it was dropped"
    );
    assert_eq!(h.state.buttons_down, 0, "no button is counted down");
    h.roundtrip(&mut c);
    assert_eq!(c.side.buttons, [], "no client hears a button");
}

#[test]
fn a_size_picked_from_the_window_menu_follows_the_pointer_until_the_next_click() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    h.state.move_to(a.id, 100, 100);
    h.dispatch();
    click_window_menu_row(&mut h, a.id, (500, 500), "Size");
    assert!(
        h.state.interaction.is_keyboard(),
        "the size outlives the release that picked it: {:?}",
        h.state.interaction
    );
    h.button(BTN_LEFT, true);
    h.button(BTN_LEFT, false);
    assert_eq!(h.state.interaction, Interaction::Idle, "the click commits");
    h.roundtrip(&mut c);
    assert_eq!(
        c.side.buttons,
        [],
        "a under the cursor hears neither the commit press nor its release"
    );
}

#[test]
fn a_motion_over_water_looks_under_the_pointer_once() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.config.wallpaper.water = reprisekit::water::Water::Calm;
    h.pointer_to(500.0, 400.0);
    for (x, due) in [(510.0, false), (900.0, true)] {
        if due {
            h.state.pointers.hovered_at = None;
        }
        super::pointer::SCENE_HITS.set(0);
        h.from(crate::inputproto::InputSource::Physical, |s| {
            s.pointer_to(
                Point::from((x, 400.0)),
                smithay::backend::input::InputTime::now(),
            )
        });
        let held = if due {
            "the hover is due"
        } else {
            "the hover just ran"
        };
        assert_eq!(super::pointer::SCENE_HITS.get(), 1, "{held}");
    }
}

#[test]
fn a_button_held_on_a_client_keeps_its_cursor_off_the_window_until_released() {
    use smithay::input::pointer::{CursorIcon, CursorImageStatus};
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    h.state.move_to(a.id, 400, 300);
    h.dispatch();
    let w = h.state.win(a.id).expect("a");
    let (client, caption, x, y) = (w.geom.client, w.geom.caption, w.x, w.y);
    h.pointer_to(
        f64::from(x + client.x + client.width / 2),
        f64::from(y + client.y + client.height / 2),
    );
    h.button(BTN_LEFT, true);
    let crosshair = CursorImageStatus::Named(CursorIcon::Crosshair);
    h.state.cursor = crosshair.clone();
    for (px, py, over) in [
        (
            f64::from(x + 10),
            f64::from(y + caption.y + 5),
            "the caption",
        ),
        (f64::from(x - 3), f64::from(y + 100), "the frame's edge"),
        (900.0, 100.0, "the desktop"),
    ] {
        h.pointer_to(px, py);
        assert_eq!(
            h.state.cursor, crosshair,
            "the client's crosshair stays over {over}"
        );
    }
    h.button(BTN_LEFT, false);
    h.pointer_to(901.0, 100.0);
    assert_eq!(
        h.state.cursor,
        CursorImageStatus::Named(CursorIcon::Default),
        "the arrow once the button is up"
    );
}

/// Over each device pixel across a window's client area and a subsurface at an odd offset, at a
/// fractional scale with the window at a layout x that lands between device pixels: the surface
/// the pointer is sent to is the one drawn there, and the point it is sent floors to the buffer
/// pixel drawn there.
#[test]
fn at_a_fractional_scale_a_client_is_sent_the_pixel_drawn_under_the_pointer() {
    use smithay::backend::renderer::element::{Element, Id};
    let mut renderer = match reprisefx::headless::renderer() {
        Ok(r) => r,
        Err(e) => return reprisekit::pins::skipped(&e),
    };
    for scale in [1.5, 1.25, 1.75] {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let fractional = smithay::output::Scale::Fractional(scale);
        o.change_current_state(None, None, Some(fractional), None);
        h.state.update_layout();
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.grid", 61, 41);
        let (sub, _) = h.map_subsurface(&mut c, t, (7, 5), (11, 9), 0xff00_ff00);
        let main = h.state.win(t.id).expect("the window").wl_surface().clone();
        h.state.move_to(t.id, 101, 51);
        if h.state.win(t.id).expect("the window").surface_origin().0 % 2 == 0 {
            h.state.move_to(t.id, 102, 51);
        }
        h.dispatch();
        let (sx, sy) = h.state.win(t.id).expect("the window").surface_origin();
        assert_ne!(
            (f64::from(sx) * scale).fract(),
            0.0,
            "x {sx} between device pixels"
        );
        let view = reprisescene::View::of(&o).expect("a mode");
        let elements = h.state.scene.render_elements_for(&mut renderer, &o);
        let geometry = |s: &WlSurface| {
            let e = elements.iter().find(|e| e.id() == &Id::from(s));
            e.expect("the surface is drawn").geometry(view.scale)
        };
        let (m, d) = (geometry(&main), geometry(&sub));
        let at = d.loc + Point::from((5, 4));
        let row = |r: smithay::utils::Rectangle<i32, _>| {
            (r.loc.x - 2..r.loc.x + r.size.w + 2).map(move |k| (k, at.y))
        };
        let column = |r: smithay::utils::Rectangle<i32, _>| {
            (r.loc.y - 2..r.loc.y + r.size.h + 2).map(move |j| (at.x, j))
        };
        let pixels = (row(m).chain(column(m))).chain(row(d).chain(column(d)));
        for (k, j) in pixels {
            let drawn = (elements.iter())
                .find(|e| e.geometry(view.scale).contains((k, j)))
                .and_then(|e| {
                    let loc = e.geometry(view.scale).loc;
                    let s = [&main, &sub]
                        .into_iter()
                        .find(|s| e.id() == &Id::from(*s))?;
                    Some((s.clone(), (k - loc.x, j - loc.y)))
                })
                .or_else(|| {
                    // A pixel of the layout box the client draws short of still goes to it.
                    let boxed = view.pixels(Rectangle::new((sx, sy).into(), (61, 41).into()));
                    let past = (k - m.loc.x, j - m.loc.y);
                    boxed.contains((k, j)).then(|| (main.clone(), past))
                });
            for (fx, fy) in [(0.1, 0.5), (0.5, 0.5), (0.9, 0.5), (0.5, 0.1), (0.5, 0.9)] {
                let device = Point::<f64, smithay::utils::Physical>::from((
                    f64::from(k) + fx,
                    f64::from(j) + fy,
                ));
                let p = view.area.loc.to_f64() + device.to_logical(view.scale);
                h.pointer_to(p.x, p.y);
                let pos = h.state.pointer_location();
                let sent = h.state.pointers.focus.clone().map(|(s, origin)| {
                    let local = (pos - origin).to_physical(view.scale);
                    (s, (local.x.floor() as i32, local.y.floor() as i32))
                });
                assert_eq!(
                    sent, drawn,
                    "at scale {scale}, device pixel ({k}, {j}) + ({fx}, {fy}): the surface and buffer pixel drawn there"
                );
            }
        }
    }
}

/// A 101x103 window at 1.25 and 1.75 draws its client a device pixel short of its layout box on
/// one axis at some places: the last pixel of the box still goes to the client, and a pointer
/// confined to the client stays on it when pushed past either far edge.
#[test]
fn at_a_fractional_scale_a_client_keeps_its_layout_box_and_its_confined_pointer() {
    for scale in [1.25, 1.75] {
        for x in 100..104 {
            let mut h = crate::harness::Harness::new();
            let o = h.output("TEST-1", 1024, 768);
            let fractional = smithay::output::Scale::Fractional(scale);
            o.change_current_state(None, None, Some(fractional), None);
            h.state.update_layout();
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "test.confine", 101, 103);
            let main = h.state.win(t.id).expect("the window").wl_surface().clone();
            let win = h.state.win(t.id).expect("the window");
            let (dx, dy) = (
                win.surface_origin().0 - win.x,
                win.surface_origin().1 - win.y,
            );
            h.state.move_to(t.id, x - dx, x - dy);
            h.dispatch();
            let (sx, sy) = h.state.win(t.id).expect("the window").surface_origin();
            assert_eq!((sx, sy), (x, x));
            let view = reprisescene::View::of(&o).expect("a mode");
            let boxed = view.pixels(Rectangle::new((sx, sy).into(), (101, 103).into()));
            let centre = |k: i32| (f64::from(k) + 0.5) / scale;
            let (right, bottom) = (
                boxed.loc.x + boxed.size.w - 1,
                boxed.loc.y + boxed.size.h - 1,
            );
            for (k, j) in [(right, boxed.loc.y + 50), (boxed.loc.x + 50, bottom)] {
                let hit = h.state.scene_hit(Point::from((centre(k), centre(j))));
                assert!(
                    matches!(&hit, Hit::Surface { surface, .. } if *surface == main),
                    "at {scale}, x {x}: device pixel ({k}, {j}) of the layout box hits the client, not {hit:?}"
                );
            }
            h.pointer_to(f64::from(sx + 50), f64::from(sy + 50));
            h.confine_pointer(&mut c, t);
            h.state.refresh_constraint();
            assert_eq!(
                h.state.pointers.constrained.as_ref(),
                Some(&main),
                "confined"
            );
            for push in [(400.0, 0.0), (0.0, 400.0)] {
                let push = Point::from(push);
                let now = smithay::backend::input::InputTime::now();
                h.state.pointer_moved(push, (push, push), now);
                h.dispatch();
                assert_eq!(
                    h.state.pointers.constrained.as_ref(),
                    Some(&main),
                    "at {scale}, x {x}: still confined after a push by {push:?}"
                );
            }
        }
    }
}

#[test]
fn at_a_fractional_scale_a_drag_from_a_window_s_last_column_is_sent_from_its_device_origin() {
    for scale in [1.5, 1.25, 1.75] {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let fractional = smithay::output::Scale::Fractional(scale);
        o.change_current_state(None, None, Some(fractional), None);
        h.state.update_layout();
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.drag", 61, 41);
        let main = h.state.win(t.id).expect("the window").wl_surface().clone();
        let view = reprisescene::View::of(&o).expect("a mode");
        let past = |sx: i32| {
            let boxed = view.pixels(Rectangle::new((sx, 0).into(), (61, 1).into()));
            let wide = boxed.size.w.max((61.0 * scale).round() as i32);
            (f64::from(wide) / scale > 61.0).then_some(wide)
        };
        let (sx, sy, wide) = (101..105)
            .find_map(|x| {
                h.state.move_to(t.id, x, 51);
                h.dispatch();
                let (sx, sy) = h.state.win(t.id).expect("the window").surface_origin();
                past(sx).map(|wide| (sx, sy, wide))
            })
            .expect("a place where the last column reaches past the client's width");
        let device = view.snap((sx, sy).into());
        let last = device.x + wide - 1;
        let layout = |k: f64, j: f64| {
            let d = Point::<f64, smithay::utils::Physical>::from((k, j));
            view.area.loc.to_f64() + d.to_logical(view.scale)
        };
        let row = f64::from(device.y + 20) + 0.5;
        let start = layout(f64::from(last) + 0.95, row);
        h.pointer_to(start.x, start.y);
        h.button(BTN_LEFT, true);
        let origin = layout(f64::from(device.x), f64::from(device.y));
        for k in [last, device.x + 30, device.x + 1] {
            for fx in [0.1, 0.5, 0.9] {
                let p = layout(f64::from(k) + fx, row);
                h.pointer_to(p.x, p.y);
                h.state.flush_motion();
                h.roundtrip(&mut c);
                assert_eq!(
                    h.state.pointers.focus.as_ref().map(|(s, _)| s),
                    Some(&main),
                    "the drag stays on the client"
                );
                let (x, _) = c.side.pointer_at;
                let want = h.state.pointer_location().x - origin.x;
                assert!(
                    (x - want).abs() <= 1.0 / 256.0,
                    "at {scale}, device column {k} + {fx}: sent x {x}, from the device origin {want}"
                );
                assert_eq!(
                    (x * scale).floor() as i32,
                    k - device.x,
                    "at {scale}, device column {k} + {fx}: the device pixel under the pointer"
                );
            }
        }
        h.button(BTN_LEFT, false);
    }
}

#[test]
fn a_pointer_confined_from_a_window_s_extra_device_column_still_moves_up_and_down() {
    let scale = 1.25;
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1024, 768);
    let fractional = smithay::output::Scale::Fractional(scale);
    o.change_current_state(None, None, Some(fractional), None);
    h.state.update_layout();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.confine", 101, 103);
    let view = reprisescene::View::of(&o).expect("a mode");
    let drawn = (101.0 * scale).round() as i32;
    let (sx, sy, boxed) = (100..104)
        .find_map(|x| {
            h.state.move_to(t.id, x, 100);
            h.dispatch();
            let (sx, sy) = h.state.win(t.id).expect("the window").surface_origin();
            let boxed = view.pixels(Rectangle::new((sx, sy).into(), (101, 103).into()));
            (boxed.size.w > drawn).then_some((sx, sy, boxed))
        })
        .expect("a place where the layout box adds a column");
    let extra = f64::from(boxed.loc.x + boxed.size.w - 1) + 0.5;
    let y = f64::from(sy + 50);
    h.pointer_to(extra / scale, y);
    h.confine_pointer(&mut c, t);
    h.state.refresh_constraint();
    let main = h.state.win(t.id).expect("the window").wl_surface().clone();
    assert_eq!(
        h.state.pointers.constrained.as_ref(),
        Some(&main),
        "confined"
    );
    let now = smithay::backend::input::InputTime::now();
    let push = Point::from((0.0, 10.0));
    h.state.pointer_moved(push, (push, push), now);
    h.dispatch();
    let at = h.state.pointer_location();
    assert_eq!(at.y, y + 10.0, "the pointer moves down");
    assert!(
        at.x < f64::from(sx) + 101.0,
        "onto the client's last column, at {at:?}"
    );
}

/// Presses `pressed`'s client area, moves `lag` px right, has `mover` ask to move from that press,
/// moves 140 px further right, and returns how far `mover`'s frame went.
fn client_move_after_lag(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    pressed: &crate::harness::Toplevel,
    mover: &crate::harness::Toplevel,
    lag: f64,
) -> (i32, i32) {
    let w = h.state.win(pressed.id).expect("the pressed window");
    let (client, x, y) = (w.geom.client, w.x, w.y);
    let (px, py) = (
        f64::from(x + client.x + client.width / 2),
        f64::from(y + client.y + client.height / 2),
    );
    let before = h
        .state
        .win(mover.id)
        .expect("the moved window")
        .frame_rect();
    h.pointer_to(px, py);
    h.button(BTN_LEFT, true);
    h.pointer_to(px + lag, py);
    h.roundtrip(c);
    let seat = c.seat().clone();
    c.side.shells[mover.shell]
        .toplevel
        ._move(&seat, c.side.button_serial);
    h.roundtrip(c);
    assert!(matches!(h.state.interaction, Interaction::Move { .. }));
    h.pointer_to(px + lag + 140.0, py);
    h.state.settle_moves();
    let after = h
        .state
        .win(mover.id)
        .expect("the moved window")
        .frame_rect();
    h.button(BTN_LEFT, false);
    (after.x - before.x, after.y - before.y)
}

#[test]
fn a_client_move_asked_after_its_drag_threshold_follows_the_pointer_from_the_press() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    h.state.move_to(a.id, 100, 100);
    h.dispatch();
    assert_eq!(
        client_move_after_lag(&mut h, &mut c, &a, &a, 8.0),
        (148, 0),
        "the frame moves as far as the pointer did since the press"
    );
}

#[test]
fn a_client_move_of_a_window_the_press_missed_grabs_where_the_pointer_is() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    h.state.move_to(a.id, 100, 100);
    let b = h.map_toplevel(&mut c, "b", 300, 200);
    h.state.move_to(b.id, 500, 400);
    h.dispatch();
    assert_eq!(
        client_move_after_lag(&mut h, &mut c, &a, &b, 8.0),
        (140, 0),
        "b moves only as far as the pointer did after its move began"
    );
}

#[test]
fn a_client_move_of_a_window_its_client_moved_since_the_press_grabs_where_the_pointer_is() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    h.state.move_to(a.id, 100, 100);
    h.dispatch();
    h.pointer_to(250.0, 200.0);
    h.button(BTN_LEFT, true);
    h.state.move_to(a.id, 180, 100);
    h.pointer_to(258.0, 200.0);
    h.roundtrip(&mut c);
    let seat = c.seat().clone();
    c.side.shells[a.shell]
        .toplevel
        ._move(&seat, c.side.button_serial);
    h.roundtrip(&mut c);
    h.pointer_to(398.0, 200.0);
    h.state.settle_moves();
    h.button(BTN_LEFT, false);
    let r = h.state.win(a.id).expect("window").frame_rect();
    assert_eq!(
        (r.x, r.y),
        (320, 100),
        "the window moves only as far as the pointer did after its move began"
    );
}

#[test]
fn a_client_move_of_a_maximized_window_restores_it_under_the_pointer_where_the_restore_grabs() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    h.state.move_to(a.id, 100, 100);
    h.state.set_maximized(a.id, true);
    h.roundtrip(&mut c);
    let work = h.state.usable_area(Some(&out));
    let press = (f64::from(work.x + work.width / 2), f64::from(work.y + 40));
    h.pointer_to(press.0, press.1);
    h.button(BTN_LEFT, true);
    h.pointer_to(press.0 + 8.0, press.1);
    h.roundtrip(&mut c);
    let seat = c.seat().clone();
    c.side.shells[a.shell]
        .toplevel
        ._move(&seat, c.side.button_serial);
    h.roundtrip(&mut c);
    h.pointer_to(press.0 + 148.0, press.1);
    h.state.settle_moves();
    h.roundtrip(&mut c);
    let w = h.state.win(a.id).expect("window");
    assert!(!w.maximized, "the drag restored it");
    let r = w.frame_rect();
    h.button(BTN_LEFT, false);
    assert_eq!(
        (press.0 as i32 + 148 - r.x, press.1 as i32 - r.y),
        (r.width / 2, 40),
        "the pointer holds the restored frame halfway along and as deep as the press"
    );
}

#[test]
fn a_window_menu_opened_under_a_resting_pointer_takes_the_click_from_the_window_under_it() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 700, 500);
    h.state.move_to(a.id, 100, 100);
    h.dispatch();
    let at = (200, 250);
    h.state.open_window_menu(a.id, at, false);
    h.dispatch();
    let row = (h.state.menus[0].items.iter())
        .position(|i| matches!(i, reprisekit::controls::menu::MenuItem::Entry { label, .. } if label.replace('&', "") == "Maximize"))
        .expect("the window menu has Maximize");
    let (x, y) = (200..900)
        .step_by(2)
        .flat_map(|y| {
            (200..900)
                .step_by(2)
                .map(move |x| (f64::from(x), f64::from(y)))
        })
        .find(|&(x, y)| h.state.menu_row_at(0, x, y) == Some(row))
        .expect("Maximize lies on TEST-1");
    h.state.close_menu();
    h.pointer_to(x, y);
    h.roundtrip(&mut c);
    assert!(
        matches!(h.state.scene_hit(h.state.pointer_location()), Hit::Surface { window: Some(w), .. } if w == a.id),
        "the pointer rests on a"
    );
    h.state.open_window_menu(a.id, at, false);
    h.dispatch();
    c.side.buttons.clear();
    h.button(BTN_LEFT, true);
    h.button(BTN_LEFT, false);
    h.roundtrip(&mut c);
    assert!(
        h.state.menus.is_empty(),
        "the press picks and closes the menu"
    );
    assert!(
        h.state.win(a.id).expect("a").maximized,
        "the press maximizes a"
    );
    assert_eq!(
        c.side.buttons,
        [],
        "a hears neither the press nor the release"
    );
}

/// A captured 1000x700 virtual screen, drawn only by `tick_now`, with a 300x200 window whose left
/// or right edge a resize holds; the pointer rests there.
fn sizing(
    edge: Edges,
) -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    crate::harness::Toplevel,
    smithay::output::Output,
) {
    let mut h = crate::harness::Harness::new();
    let o = captured_screen(&mut h);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.state.move_to(t.id, 300, 100);
    crate::virtualout::tick_now(&mut h.state, &o);
    h.roundtrip(&mut c);
    let r = h.state.win(t.id).expect("window").frame_rect();
    let x = if edge == Edges::LEFT {
        r.x
    } else {
        r.right() - 1
    };
    h.pointer_to(f64::from(x), 200.0);
    h.state.begin_resize(t.id, edge);
    h.roundtrip(&mut c);
    c.side.shells[t.shell].asks.clear();
    (h, c, t, o)
}

/// A captured 1000x700 virtual screen that only `tick_now` draws.
pub(crate) fn captured_screen(h: &mut crate::harness::Harness) -> smithay::output::Output {
    use crate::virtualout::{Kind, Spec, create, tick_now};
    let spec = Spec {
        size: (1000, 700),
        refresh: 60_000,
        scale: 1.0,
        transform: smithay::utils::Transform::Normal,
        position: (0, 0),
    };
    let o = create(&mut h.state, "REMOTE-1", spec, Kind::Remote);
    h.state.update_layout();
    h.dispatch();
    let mut capture = h.connect_capture((1000, 700));
    capture.ext_session(h);
    tick_now(&mut h.state, &o);
    assert!(crate::backend::draws_pointer_frames(&h.state, &o));
    // The session lasts as long as its client.
    std::mem::forget(capture);
    o
}

/// Move the pointer `n` pixels right, one per motion.
fn nudge(h: &mut crate::harness::Harness, n: i32) {
    for _ in 0..n {
        let p = h.state.pointer_location();
        h.pointer_to(p.x + 1.0, p.y);
    }
}

#[test]
fn a_dragged_edge_asks_the_client_for_one_size_a_frame() {
    for (edge, widths) in [(Edges::RIGHT, [340, 350]), (Edges::LEFT, [260, 250])] {
        let (mut h, mut c, t, o) = sizing(edge);
        nudge(&mut h, 40);
        h.roundtrip(&mut c);
        assert_eq!(c.side.shells[t.shell].asks, [], "{edge:?}: before a frame");
        crate::virtualout::tick_now(&mut h.state, &o);
        nudge(&mut h, 10);
        crate::virtualout::tick_now(&mut h.state, &o);
        crate::virtualout::tick_now(&mut h.state, &o);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.shells[t.shell].asks,
            widths.map(|w| (w, 200)),
            "{edge:?}: 50 motions, 2 frames that follow one and 1 that follows none"
        );
    }
}

#[test]
fn a_resize_that_ends_between_frames_sends_its_last_size() {
    type End = fn(&mut State, WindowId);
    let ends: [(&str, End); 3] = [
        ("released", |s, _| s.end_interaction()),
        ("taken away", |s, _| s.cancel_interaction()),
        ("cut short", |s, w| s.cancel_interaction_for(w)),
    ];
    for (how, end) in ends {
        let (mut h, mut c, t, _o) = sizing(Edges::RIGHT);
        nudge(&mut h, 40);
        end(&mut h.state, t.id);
        assert_eq!(h.state.interaction, Interaction::Idle);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.shells[t.shell].asks.last(),
            Some(&(340, 200)),
            "{how}"
        );
    }
}

#[test]
fn a_resize_sends_each_size_where_no_frame_will_come() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.state.move_to(t.id, 300, 100);
    let r = h.state.win(t.id).expect("window").frame_rect();
    h.pointer_to(f64::from(r.right() - 1), 200.0);
    h.state.begin_resize(t.id, Edges::RIGHT);
    h.roundtrip(&mut c);
    c.side.shells[t.shell].asks.clear();
    crate::backend::take_asks();
    nudge(&mut h, 3);
    assert_eq!(
        crate::backend::take_scene_outputs(),
        Vec::<String>::new(),
        "a right edge moves nothing"
    );
    h.roundtrip(&mut c);
    assert_eq!(
        c.side.shells[t.shell].asks,
        [(301, 200), (302, 200), (303, 200)]
    );
}

#[test]
fn a_size_starts_from_the_size_a_program_took_while_a_configure_was_on_its_way() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.state.request_size(t.id, 320, 220);
    h.roundtrip(&mut c);
    // The bar's new bounds go out as the program grows for a new text size.
    let mut bar = h.connect();
    h.map_reserving_panel(&mut bar, 40);
    c.side.shells[t.shell].floor = (500, 400);
    h.resize_self(&mut c, t, 500, 400);
    h.roundtrip(&mut c);
    c.side.shells[t.shell].asks.clear();
    h.state.begin_key_size(t.id);
    h.state.interaction_key(crate::keys::KEY_Right);
    h.roundtrip(&mut c);
    assert_eq!(c.side.shells[t.shell].asks, [(500, 400)]);
}

#[test]
fn a_keyboard_size_sends_each_step_before_a_frame() {
    use crate::keys::KEY_Right;
    let mut h = crate::harness::Harness::new();
    let o = captured_screen(&mut h);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.state.move_to(t.id, 300, 100);
    crate::virtualout::tick_now(&mut h.state, &o);
    h.state.begin_key_size(t.id);
    h.state.interaction_key(KEY_Right);
    h.roundtrip(&mut c);
    c.side.shells[t.shell].asks.clear();
    h.state.interaction_key(KEY_Right);
    h.state.interaction_key(KEY_Right);
    h.roundtrip(&mut c);
    let step = crate::keyboard::KEY_STEP;
    assert_eq!(
        c.side.shells[t.shell].asks,
        [(300 + step, 200), (300 + 2 * step, 200)]
    );
}
