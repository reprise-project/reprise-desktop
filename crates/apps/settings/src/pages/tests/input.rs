use super::*;
use crate::model::{COMPOSE_KEY, CURSOR_SIZES};
use reprisebus::locale::Keyboard;

#[test]
fn the_text_and_keys_page_geometry() {
    let s = built();
    let p = Page::TextKeys;
    assert_eq!(rect(&s, p, "text_size"), Rect::new(94, 44, 80, 21));
    assert_eq!(rect(&s, p, "sticky_group"), Rect::new(20, 72, 358, 99));
    assert_eq!(rect(&s, p, "sticky_keys"), Rect::new(32, 109, 13, 13));
    assert_eq!(rect(&s, p, "sticky_lock"), Rect::new(32, 131, 13, 13));
    assert_eq!(
        rect(&s, p, "sticky_two_keys_off"),
        Rect::new(32, 153, 13, 13)
    );
    assert_eq!(rect(&s, p, "slow_group"), Rect::new(20, 175, 358, 110));
    assert_eq!(rect(&s, p, "slow_keys"), Rect::new(32, 214, 13, 13));
    assert_eq!(rect(&s, p, "slow_delay_value"), Rect::new(286, 236, 80, 13));
    assert_eq!(
        rect(&s, p, "slow_keys_delay"),
        Rect::new(78, 252, 238, trackbar::HEIGHT)
    );
    assert_eq!(rect(&s, p, "bounce_group"), Rect::new(20, 289, 358, 89));
    assert_eq!(rect(&s, p, "bounce_keys"), Rect::new(32, 307, 13, 13));
    assert_eq!(
        rect(&s, p, "bounce_delay_value"),
        Rect::new(286, 329, 80, 13)
    );
    assert_eq!(
        rect(&s, p, "bounce_keys_delay"),
        Rect::new(78, 345, 238, trackbar::HEIGHT)
    );
    assert_eq!(rect(&s, p, "shortcuts_group"), Rect::new(20, 382, 358, 85));
    assert_eq!(rect(&s, p, "key_shortcuts"), Rect::new(32, 400, 13, 13));
    assert_eq!(rect(&s, p, "shortcuts_note"), Rect::new(50, 417, 316, 26));
    assert_eq!(
        rect(&s, p, "high_contrast_shortcut"),
        Rect::new(32, 449, 13, 13)
    );
    inside_page(&s, p);
}

/// The Shortcuts group, its note wrapping to the group's width, the High Contrast shortcut's
/// check box under it.
#[test]
fn the_shortcuts_group_pins_its_pixels_in_every_look() {
    let pins = [
        Settings::default(),
        Settings {
            key_shortcuts: false,
            high_contrast_shortcut: false,
            ..Settings::default()
        },
    ]
    .map(|s| group_pins(&with(&s), Page::TextKeys, "shortcuts_group"));
    check_rows("shortcuts_group", &["on", "off"], &pins);
}

#[test]
fn the_pointer_and_alerts_page_geometry() {
    let s = built();
    let p = Page::PointerAlerts;
    assert_eq!(rect(&s, p, "mouse_keys_group"), Rect::new(20, 44, 358, 120));
    assert_eq!(rect(&s, p, "mouse_keys"), Rect::new(32, 62, 13, 13));
    assert_eq!(
        rect(&s, p, "mouse_keys_num_lock"),
        Rect::new(32, 84, 13, 13)
    );
    assert_eq!(
        rect(&s, p, "mouse_keys_speed"),
        Rect::new(148, 104, 184, trackbar::HEIGHT)
    );
    assert_eq!(
        rect(&s, p, "mouse_keys_acceleration"),
        Rect::new(148, 132, 184, trackbar::HEIGHT)
    );
    assert_eq!(rect(&s, p, "locate_group"), Rect::new(20, 170, 358, 62));
    assert_eq!(rect(&s, p, "locate_pointer"), Rect::new(32, 188, 13, 13));
    assert_eq!(rect(&s, p, "visual_group"), Rect::new(20, 238, 358, 134));
    assert_eq!(rect(&s, p, "visual_bell"), Rect::new(146, 274, 150, 21));
    assert_eq!(
        rect(&s, p, "taskbar_attention_flash"),
        Rect::new(242, 324, 50, 20)
    );
    inside_page(&s, p);
}

/// The MouseKeys group, Num Lock's check box under the switch, on and off.
#[test]
fn the_mouse_keys_group_pins_its_pixels_in_every_look() {
    let pins = [
        Settings {
            mouse_keys: true,
            mouse_keys_num_lock: true,
            ..Settings::default()
        },
        Settings {
            mouse_keys: false,
            ..Settings::default()
        },
    ]
    .map(|s| group_pins(&with(&s), Page::PointerAlerts, "mouse_keys_group"));
    check_rows("mouse_keys_group", &["on", "off"], &pins);
}

#[test]
fn text_and_keys_values_go_in_and_come_back_out() {
    let want = Settings {
        sticky_keys: true,
        sticky_lock: false,
        sticky_two_keys_off: true,
        slow_keys: false,
        slow_keys_delay: 15,
        bounce_keys: true,
        bounce_keys_delay: 3,
        key_shortcuts: false,
        high_contrast_shortcut: false,
        text_size: 175,
        ..Settings::default()
    };
    let s = with(&want);
    let page = &s.pages[Page::TextKeys.index()];
    assert_eq!(page.track_pos("slow_keys_delay"), Some(12));
    assert_eq!(page.track_pos("bounce_keys_delay"), Some(2));
    assert_eq!(page.combo_selected("text_size"), Some(3));
    assert_eq!(page.checked("sticky_lock"), Some(false));
    assert_eq!(page.checked("key_shortcuts"), Some(false));
    assert_eq!(page.checked("high_contrast_shortcut"), Some(false));
    assert_eq!(
        lines(&s, Page::TextKeys, "slow_delay_value"),
        ["1.5 seconds"]
    );
    assert_eq!(
        lines(&s, Page::TextKeys, "bounce_delay_value"),
        ["0.3 seconds"]
    );
    let enabled = |id: &str| match &page.item(id).unwrap().control {
        Control::Check { enabled, .. } | Control::Label { enabled, .. } => *enabled,
        Control::TrackBar(t) => t.enabled,
        _ => panic!("{id} greys"),
    };
    assert!(enabled("sticky_lock") && enabled("sticky_two_keys_off"));
    assert!(!enabled("slow_keys_delay") && !enabled("slow_delay_label"));
    assert!(enabled("bounce_keys_delay") && enabled("bounce_delay_label"));
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(got, want);
}

/// Runs in a child of its own: the separators are read once.
#[test]
fn the_key_delays_take_the_locales_decimal_separator() {
    const NAME: &str = "pages::tests::input::the_key_delays_take_the_locales_decimal_separator";
    if std::env::var_os("REPRISE_LOCALE_DIR").is_some() {
        let s = with(&Settings {
            slow_keys_delay: 15,
            bounce_keys_delay: 3,
            ..Settings::default()
        });
        assert_eq!(
            lines(&s, Page::TextKeys, "slow_delay_value"),
            ["1,5 seconds"]
        );
        assert_eq!(
            lines(&s, Page::TextKeys, "bounce_delay_value"),
            ["0,3 seconds"]
        );
        return;
    }
    let root = std::env::temp_dir().join(format!("reprise-delays-{}", std::process::id()));
    std::fs::create_dir_all(root.join("de")).unwrap();
    let kit = "number-group-separator = .\nnumber-decimal-separator = ,\n";
    std::fs::write(root.join("de/reprisekit.ftl"), kit).unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", NAME])
        .env("REPRISE_LOCALE_DIR", &root)
        .env("REPRISE_TEST_LOCALE", "1")
        .env("LC_ALL", "de_XX")
        .env_remove("LANGUAGE")
        .output()
        .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && text.contains("1 passed"),
        "the child failed:\n{text}"
    );
}

#[test]
fn pointer_and_alerts_values_go_in_and_come_back_out() {
    let want = Settings {
        mouse_keys: false,
        mouse_keys_num_lock: false,
        mouse_keys_speed: 700,
        mouse_keys_acceleration: 20,
        locate_pointer: true,
        visual_bell: "screen".into(),
        ..Settings::default()
    };
    let s = with(&want);
    let page = &s.pages[Page::PointerAlerts.index()];
    assert_eq!(page.track_pos("mouse_keys_speed"), Some(6));
    assert_eq!(page.track_pos("mouse_keys_acceleration"), Some(6));
    assert_eq!(page.checked("mouse_keys_num_lock"), Some(false));
    assert_eq!(page.checked("locate_pointer"), Some(true));
    assert_eq!(page.combo_selected("visual_bell"), Some(2));
    let enabled = |id: &str| match &page.item(id).unwrap().control {
        Control::Check { enabled, .. } => *enabled,
        Control::TrackBar(t) => t.enabled,
        _ => panic!("{id} greys"),
    };
    assert!(!enabled("mouse_keys_speed") && !enabled("mouse_keys_num_lock"));
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(got, want);
}

#[test]
fn double_click_speed_reads_slow_to_fast() {
    let mut s = built();
    let p = Page::Mouse;
    assert_eq!(lines(&s, p, "double_click_slow"), ["Slow"]);
    assert_eq!(lines(&s, p, "double_click_fast"), ["Fast"]);
    assert_eq!(lines(&s, p, "double_click_value"), ["500 ms"]);
    assert_eq!(s.pages[p.index()].track_pos("double_click_ms"), Some(8));
    let mut got = Settings::default();
    s.pages[p.index()].set_track("double_click_ms", 14);
    read_one(&s, "double_click_ms", &mut got);
    assert_eq!(got.double_click_ms, 200);
    follow(&mut s, &got);
    assert_eq!(lines(&s, p, "double_click_value"), ["200 ms"]);
    s.pages[p.index()].set_track("double_click_ms", 0);
    read_one(&s, "double_click_ms", &mut got);
    assert_eq!(got.double_click_ms, 900);
}

#[test]
fn pointer_speed_reads_its_step_from_one_at_slow_to_twenty_one_at_fast() {
    let mut s = built();
    for (p, id, value) in [
        (Page::Mouse, "mouse_speed", "mouse_speed_value"),
        (Page::Touchpad, "touchpad_speed", "touchpad_speed_value"),
    ] {
        assert_eq!(lines(&s, p, value), ["11 of 21"], "{id}");
        let mut got = Settings::default();
        for (pos, shown) in [(0, "1 of 21"), (7, "8 of 21"), (20, "21 of 21")] {
            s.pages[p.index()].set_track(id, pos);
            read_one(&s, id, &mut got);
            follow(&mut s, &got);
            assert_eq!(lines(&s, p, value), [shown], "{id} at {pos}");
        }
    }
}

#[test]
fn scroll_speed_reads_a_percent_from_a_fifth_to_four_times() {
    let mut s = built();
    for (p, id, value) in [
        (Page::Mouse, "mouse_scroll_speed", "mouse_scroll_value"),
        (
            Page::Touchpad,
            "touchpad_scroll_speed",
            "touchpad_scroll_value",
        ),
    ] {
        assert_eq!(lines(&s, p, value), ["100%"], "{id}");
        assert_eq!(s.pages[p.index()].track_pos(id), Some(4), "{id}");
        let mut got = Settings::default();
        s.pages[p.index()].set_track(id, 0);
        read_one(&s, id, &mut got);
        follow(&mut s, &got);
        assert_eq!(lines(&s, p, value), ["20%"], "{id}");
        s.pages[p.index()].set_track(id, 19);
        read_one(&s, id, &mut got);
        follow(&mut s, &got);
        assert_eq!(lines(&s, p, value), ["400%"], "{id}");
    }
}

#[test]
fn mousekeys_trackbars_have_slow_and_fast_ends() {
    let s = built();
    let p = Page::PointerAlerts;
    for id in ["mk_speed_slow", "mk_accel_slow"] {
        assert_eq!(lines(&s, p, id), ["Slow"]);
    }
    for id in ["mk_speed_fast", "mk_accel_fast"] {
        assert_eq!(lines(&s, p, id), ["Fast"]);
    }
    let off = under("classic");
    assert!(
        !enabled_on(&off, p, "mk_accel_fast"),
        "the ends grey with MouseKeys off"
    );
}

#[test]
fn the_magnifier_filters_page_geometry() {
    let s = built();
    let p = Page::MagnifierFilters;
    assert_eq!(rect(&s, p, "cf_group"), Rect::new(20, 44, 358, 110));
    assert_eq!(rect(&s, p, "color_filter"), Rect::new(106, 62, 150, 21));
    assert_eq!(rect(&s, p, "cf_preview"), Rect::new(266, 60, 100, 28));
    assert_eq!(
        rect(&s, p, "color_filter_intensity"),
        Rect::new(96, 96, 222, trackbar::HEIGHT)
    );
    assert_eq!(rect(&s, p, "cf_note"), Rect::new(32, 132, 334, 13));
    assert_eq!(rect(&s, p, "mag_group"), Rect::new(20, 164, 358, 93));
    assert_eq!(rect(&s, p, "magnifier_follow"), Rect::new(32, 184, 13, 13));
    assert_eq!(rect(&s, p, "mag_note"), Rect::new(32, 206, 334, 39));
    assert_eq!(rect(&s, p, "reader_group"), Rect::new(20, 339, 358, 97));
    assert_eq!(rect(&s, p, "screen_reader"), Rect::new(32, 359, 13, 13));
    assert_eq!(
        rect(&s, p, "screen_reader_logon"),
        Rect::new(32, 381, 13, 13)
    );
    assert_eq!(rect(&s, p, "reader_missing"), Rect::new(32, 414, 334, 13));
    inside_page(&s, p);
    reprisekit::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let page = &s.pages[p.index()];
    let note = page.item("mag_note").unwrap();
    let Control::Lines(lines) = &note.control else {
        panic!("the note is lines");
    };
    wrapped(text.dialog(page.font), lines, note.rect, px);
    let check = "When zoomed in, follow the text cursor and focus";
    let w = text.measure(check, false, px);
    assert!(w <= 334 - 18, "{check:?} is {w} px, past the group");
}

/// The filter combo stands for its name, the trackbar for the percent, the
/// magnifier's check box for "pointer+focus"; the intensity greys with no correction.
#[test]
fn color_filter_values_go_in_and_come_back_out() {
    let want = Settings {
        color_filter: "tritanopia".into(),
        color_filter_intensity: 40,
        magnifier_follow: "pointer".into(),
        ..Settings::default()
    };
    let mut s = with(&want);
    let page = &s.pages[Page::MagnifierFilters.index()];
    assert_eq!(page.checked("magnifier_follow"), Some(false));
    assert_eq!(page.combo_selected("color_filter"), Some(5));
    assert_eq!(page.track_pos("color_filter_intensity"), Some(40));
    match &page.item("cf_intensity_value").unwrap().control {
        Control::Label { text, enabled, .. } => {
            assert_eq!(text, "40%");
            assert!(*enabled);
        }
        _ => panic!("a label"),
    }
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(got, want);
    let gray = Settings {
        color_filter: "grayscale".into(),
        ..want
    };
    follow(&mut s, &gray);
    match &s.pages[Page::MagnifierFilters.index()]
        .item("color_filter_intensity")
        .unwrap()
        .control
    {
        Control::TrackBar(t) => assert!(!t.enabled, "grayscale takes no intensity"),
        _ => panic!("a trackbar"),
    }
}

#[test]
fn the_color_filter_preview_draws_the_pending_filter() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let at = Page::MagnifierFilters.index();
    let mut want = Settings {
        color_filter: "grayscale".into(),
        ..Settings::default()
    };
    let mut s = with(&want);
    let r = s.on_page(crate::magnifierpage::preview_rect(Area::MIN));
    let pixel = |s: &PropSheet, x: i32, y: i32| {
        let mut c = Canvas::new(s.size.0 as u32, s.size.1 as u32);
        form::draw(
            &mut c,
            &text,
            &Theme::default().paint(),
            &s.pages[at],
            false,
            px,
        );
        c.get(r.x + x, r.y + y)
    };
    assert_eq!(pixel(&s, 0, 0), 0xff80_8080, "the frame's outer shadow");
    assert_eq!(pixel(&s, 2, 2), 0xffd0_3030, "red as it is");
    assert_eq!(pixel(&s, 2, 16), 0xff52_5252, "red in grayscale");
    assert_eq!(pixel(&s, 2 + 4 * 16, 16), 0xff5e_5e5e, "blue in grayscale");
    want.color_filter = "invert".into();
    follow(&mut s, &want);
    assert_eq!(pixel(&s, 2, 16), 0xff2f_cfcf, "red inverted");
    want.color_filter = "none".into();
    follow(&mut s, &want);
    assert_eq!(pixel(&s, 2, 16), 0xffd0_3030, "no filter: red again");
}

#[test]
fn the_keyboard_page_geometry() {
    let s = built();
    assert_eq!(
        rect(&s, Page::Keyboard, "keyboard_group"),
        Rect::new(20, 44, 358, 255)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, KB_LAYOUTS),
        Rect::new(116, 62, 169, 72)
    );
    assert_eq!(rect(&s, Page::Keyboard, KB_ADD), Rect::new(291, 62, 75, 23));
    assert_eq!(
        rect(&s, Page::Keyboard, KB_REMOVE),
        Rect::new(291, 89, 75, 23)
    );
    assert_eq!(rect(&s, Page::Keyboard, KB_UP), Rect::new(291, 116, 75, 23));
    assert_eq!(
        rect(&s, Page::Keyboard, KB_DOWN),
        Rect::new(291, 143, 75, 23)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, KB_SWITCH_NOTE),
        Rect::new(116, 139, 169, 13)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "layout_per_window").y,
        173,
        "the check sits under the Move Down button"
    );
    assert_eq!(
        rect(&s, Page::Keyboard, KB_COMPOSE),
        Rect::new(116, 193, 90, 21)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, KB_CAPS),
        Rect::new(274, 193, 92, 21)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, KB_MODEL),
        Rect::new(116, 219, 90, 21)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "kb_options"),
        Rect::new(274, 219, 92, 20)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "options_hint"),
        Rect::new(32, 245, 334, 13)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "repeat_rate"),
        Rect::new(116, 263, 50, 20)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "repeat_delay"),
        Rect::new(272, 263, 50, 20)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "rate_units"),
        Rect::new(172, 267, 50, 13)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "delay_units"),
        Rect::new(328, 267, 20, 13)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "osd_group"),
        Rect::new(20, 307, 358, 60)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "osd_caps_lock"),
        Rect::new(32, 325, 13, 13)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "osd_num_lock"),
        Rect::new(199, 325, 13, 13)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "osd_layout"),
        Rect::new(32, 345, 13, 13)
    );
    assert_eq!(
        rect(&s, Page::Keyboard, "osk_group"),
        Rect::new(20, 375, 358, 40)
    );
    inside_page(&s, Page::Keyboard);
}

#[test]
fn the_shortcuts_page_geometry() {
    let s = built();
    assert_eq!(
        rect(&s, Page::Shortcuts, "shortcuts_group"),
        Rect::new(20, 44, 358, 438)
    );
    assert_eq!(
        rect(&s, Page::Shortcuts, "shortcut_overlay"),
        Rect::new(32, 62, 13, 13)
    );
    assert_eq!(
        rect(&s, Page::Shortcuts, "shortcut_overlay_ms"),
        Rect::new(250, 58, 50, 20)
    );
    assert_eq!(shortcuts(Area::MIN), Rect::new(32, 80, 334, 368));
    assert_eq!(
        rect(&s, Page::Shortcuts, SC_ADD),
        Rect::new(129, 452, 75, 23)
    );
    assert_eq!(
        rect(&s, Page::Shortcuts, SC_EDIT),
        Rect::new(210, 452, 75, 23)
    );
    assert_eq!(
        rect(&s, Page::Shortcuts, SC_REMOVE),
        Rect::new(291, 452, 75, 23)
    );
    inside_page(&s, Page::Shortcuts);

    let lv = new_shortcut_list();
    let lay = listview::layout(
        &lv,
        shortcuts(Area::MIN),
        &reprisekit::controls::metrics::ControlMetrics::CLASSIC,
    );
    assert_eq!(lay.rows, 20, "twenty rows of 17 px under the header");
    // The default list is longer than twenty rows, so the vertical bar is up; at 16 or 17 px the columns leave it room and no horizontal one appears.
    for (scroll, action) in [(16, 194), (17, 193)] {
        let cm = reprisekit::controls::metrics::ControlMetrics {
            scroll,
            ..reprisekit::controls::metrics::ControlMetrics::CLASSIC
        };
        let mut full = new_shortcut_list();
        fill_shortcuts(&mut full, &Settings::default(), &[], &|a| a.into());
        fit_shortcut_columns(&mut full, &cm, shortcuts(Area::MIN));
        assert_eq!(full.columns[1].width, action);
        let lay = listview::layout(&full, shortcuts(Area::MIN), &cm);
        assert!(lay.scrollbar.is_some());
        assert!(lay.hscroll.is_none(), "no horizontal bar at {scroll}");
        assert_eq!(lay.rows, 20);
    }
}

#[test]
fn the_layouts_list_names_each_layout_and_its_buttons_follow_it() {
    let two = Settings {
        kb_layout: "us,hu".into(),
        ..Settings::default()
    };
    let mut s = with(&two);
    let rows = |s: &PropSheet| match &s.pages[Page::Keyboard.index()]
        .item(KB_LAYOUTS)
        .unwrap()
        .control
    {
        Control::ListBox { list, .. } => list.items.clone(),
        _ => panic!("a list box"),
    };
    let enabled = |s: &PropSheet, id: &str| match &s.pages[Page::Keyboard.index()]
        .item(id)
        .unwrap()
        .control
    {
        Control::Button { enabled, .. } => *enabled,
        _ => panic!("{id} is a button"),
    };
    assert_eq!(rows(&s), vec!["English (US)", "Hungarian"]);
    assert!(enabled(&s, KB_ADD));
    assert!(!enabled(&s, KB_REMOVE), "nothing picked");
    assert!(!enabled(&s, KB_UP));
    assert!(!enabled(&s, KB_DOWN));
    fill_layouts(&mut s, &two, &reg(), &system_layout(None, None), Some(1));
    assert!(enabled(&s, KB_REMOVE));
    assert!(enabled(&s, KB_UP));
    assert!(!enabled(&s, KB_DOWN), "the last cannot move down");
    s.pages[Page::Keyboard.index()].focus_id(KB_UP);
    fill_layouts(&mut s, &two, &reg(), &system_layout(None, None), Some(0));
    assert!(!enabled(&s, KB_UP), "the first cannot move up");
    assert!(enabled(&s, KB_DOWN));
    assert_eq!(
        s.pages[Page::Keyboard.index()].focus(),
        s.pages[Page::Keyboard.index()].index_of(KB_LAYOUTS),
        "the focus leaves the greyed button for the list"
    );
    let four = Settings {
        kb_layout: "us,hu,de,fr".into(),
        ..Settings::default()
    };
    fill_layouts(&mut s, &four, &reg(), &system_layout(None, None), None);
    assert!(!enabled(&s, KB_ADD), "four is the most");
    assert_eq!(rows(&s)[2], "de", "an unknown code shows as itself");
}

/// What an empty list gives with `layout` and `variant` from localed.
fn localed(layout: &str, variant: &str) -> Vec<(String, String)> {
    let k = Keyboard {
        layout: layout.into(),
        variant: variant.into(),
        ..Keyboard::default()
    };
    system_layout(None, Some(&k))
}

#[test]
fn an_empty_layout_list_shows_the_layout_in_use_greyed() {
    let pair = |l: &str, v: &str| (l.to_string(), v.to_string());
    let hu = localed("hu,us", "qwerty,");
    assert_eq!(system_layout(None, None), [pair("us", "")]);
    assert_eq!(hu, [pair("hu", "qwerty"), pair("us", "")]);
    let k = Keyboard {
        layout: "hu".into(),
        ..Keyboard::default()
    };
    assert_eq!(system_layout(Some("de,us"), Some(&k)), [pair("de", "")]);
    let mut s = with(&Settings::default());
    let list = |s: &mut PropSheet| match s.pages[Page::Keyboard.index()]
        .item_mut(KB_LAYOUTS)
        .map(|i| &mut i.control)
    {
        Some(Control::ListBox { list, .. }) => list.clone(),
        _ => panic!("a list box"),
    };
    let l = list(&mut s);
    assert_eq!(
        (l.items.as_slice(), l.greyed.as_slice(), l.selected),
        (
            &["English (US) (system default)".to_string()][..],
            &[true][..],
            None
        )
    );
    if let Some(Control::ListBox { list, .. }) = s.pages[Page::Keyboard.index()]
        .item_mut(KB_LAYOUTS)
        .map(|i| &mut i.control)
    {
        list.selected = Some(0);
    }
    follow(&mut s, &Settings::default());
    assert!(
        !enabled_on(&s, Page::Keyboard, KB_REMOVE),
        "nothing to remove"
    );
    assert!(!enabled_on(&s, Page::Keyboard, KB_UP), "nothing to move");
    assert!(!enabled_on(&s, Page::Keyboard, KB_DOWN), "nothing to move");
    fill_layouts(
        &mut s,
        &Settings::default(),
        &reg(),
        &localed("hu", ""),
        None,
    );
    assert_eq!(list(&mut s).items, ["Hungarian (system default)"]);
    assert!(enabled_on(&s, Page::Keyboard, KB_ADD));
    let four = localed("hu,us,de,fr", "");
    fill_layouts(&mut s, &Settings::default(), &reg(), &four, None);
    assert!(
        !enabled_on(&s, Page::Keyboard, KB_ADD),
        "they stay in front of an added one, and four is the most"
    );
}

#[test]
fn the_keyboard_page_names_its_switch_keys_and_units() {
    let s = built();
    let p = Page::Keyboard;
    assert_eq!(
        lines(&s, p, KB_SWITCH_NOTE),
        ["Shift+Left Alt switches them."]
    );
    assert_eq!(lines(&s, p, "rate_units"), ["a second"]);
}

#[test]
fn the_switch_note_follows_the_next_layout_keys() {
    let mut s = built();
    let rebound = [
        Shortcut::new("Super+space", "next-layout", ""),
        Shortcut::new("Alt+Shift_R", "next-layout", ""),
    ];
    show_keys(&mut s, &rebound);
    assert_eq!(
        lines(&s, Page::Keyboard, KB_SWITCH_NOTE),
        ["Super+Space or Alt+Right Shift switches them."]
    );
    show_keys(&mut s, &[]);
    assert_eq!(
        lines(&s, Page::Keyboard, KB_SWITCH_NOTE),
        ["No key switches them."]
    );
}

#[test]
fn the_shortcut_list_shows_key_caps_and_the_actions_plain_name() {
    let mut lv = new_shortcut_list();
    let s = Settings {
        shortcuts: vec![
            Shortcut::new("Super+Return", "terminal", ""),
            Shortcut::new("Super+t", "spawn", "foot"),
            Shortcut::new("Shift+Alt_L", "next-layout", ""),
        ],
        ..Settings::default()
    };
    fill_shortcuts(&mut lv, &s, &[], &|a| a.into());
    assert_eq!(lv.rows.len(), 3);
    assert_eq!(lv.rows[0].cells, vec!["Super+Enter", "Terminal"]);
    assert_eq!(lv.rows[1].cells, vec!["Super+T", "Run foot"]);
    assert_eq!(
        lv.rows[2].cells,
        vec!["Shift+Left Alt", "Next keyboard layout"]
    );
    assert!(lv.checks.is_none());
}

#[test]
fn program_rows_follow_the_binds() {
    let s = crate::model::load(
        "[[global_shortcuts]]\napp = \"t\"\nid = \"talk\"\ndescription = \"Hold to talk\"\nkeys = \"\"\n[portal]\nshortcuts_denied = [\"n\"]\n",
    );
    let mut l = new_shortcut_list();
    fill_shortcuts(&mut l, &s, &[], &|a| {
        if a == "t" { "Taltos".into() } else { a.into() }
    });
    let n = s.shortcuts.len();
    assert_eq!(l.rows[n].cells, ["None", "Taltos: Hold to talk"]);
    assert_eq!(l.rows[n + 1].cells, ["", "n: not allowed"]);
}

#[test]
fn the_options_line_names_the_layouts_where_the_compose_key_does_something_else() {
    let line = |layouts: &str, variants: &str, options: &str| {
        let s = with(&Settings {
            kb_layout: layouts.into(),
            kb_variant: variants.into(),
            kb_options: options.into(),
            ..Settings::default()
        });
        lines(&s, Page::Keyboard, KB_OPTIONS_NOTE).remove(0)
    };
    let hint = tr!("pages-input-options-hint");
    assert_eq!(
        line("us,hu", "", "compose:ralt"),
        "The Compose key does something else in Hungarian. Pick another key."
    );
    assert_eq!(
        line("us,us", ",colemak", "compose:caps"),
        "The Compose key does something else in us (colemak). Pick another key."
    );
    assert_eq!(
        line("us,hu,de", "", "compose:ralt"),
        "The Compose key does something else in Hungarian and de. Pick another key."
    );
    for composes in ["compose:rwin", "compose:lwin-altgr", "compose:caps-altgr"] {
        assert_eq!(line("us,hu", "", composes), hint, "{composes}");
    }
    assert_eq!(line("us,hu", "", ""), hint, "no Compose key");
    assert_eq!(line("hu", "", "compose:ralt"), hint, "it composes there");
}

#[test]
fn the_compose_and_caps_lock_drop_downs_edit_the_options_field() {
    let want = Settings {
        kb_options: "grp:alt_shift_toggle,compose:lwin-altgr".into(),
        ..Settings::default()
    };
    let mut s = with(&want);
    let p = Page::Keyboard;
    let (shown, at) = rows(&s, p, KB_COMPOSE);
    assert_eq!(shown.len(), COMPOSE_KEY.rows.len() + 1);
    assert_eq!(
        (shown[at].as_str(), at),
        ("compose:lwin-altgr", COMPOSE_KEY.rows.len()),
        "a compose id the list lacks shows as itself"
    );
    assert_eq!(s.pages[p.index()].combo_selected(KB_CAPS), Some(0));
    let mut got = want.clone();
    pick(&mut s, &mut got, p, KB_COMPOSE, 1);
    assert_eq!(got.kb_options, "grp:alt_shift_toggle,compose:ralt");
    pick(&mut s, &mut got, p, KB_CAPS, 1);
    assert_eq!(
        got.kb_options,
        "grp:alt_shift_toggle,compose:ralt,ctrl:nocaps"
    );
    assert_eq!(
        rows(&s, p, KB_COMPOSE).0.len(),
        COMPOSE_KEY.rows.len(),
        "the id's own row goes once it is replaced"
    );
    let edit = |s: &PropSheet| match &s.pages[p.index()].item("kb_options").unwrap().control {
        Control::Edit { edit, .. } => edit.text().to_string(),
        _ => panic!("kb_options is an edit"),
    };
    assert_eq!(
        edit(&s),
        got.kb_options,
        "the Options field follows the picks"
    );
    if let Some(Control::Edit { edit, .. }) = s.pages[p.index()]
        .item_mut("kb_options")
        .map(|i| &mut i.control)
    {
        *edit = reprisekit::textedit::TextEdit::new("caps:escape", false);
    }
    read_one(&s, "kb_options", &mut got);
    follow(&mut s, &got);
    assert_eq!(s.pages[p.index()].combo_selected(KB_COMPOSE), Some(0));
    assert_eq!(s.pages[p.index()].combo_selected(KB_CAPS), Some(2));
    let mut back = Settings::default();
    read_all(&s, &mut back);
    assert_eq!(back.kb_options, "caps:escape");
}

#[test]
fn the_mouse_page_geometry() {
    let s = built();
    let p = Page::Mouse;
    assert_eq!(rect(&s, p, "mouse_group"), Rect::new(20, 44, 358, 238));
    assert_eq!(
        rect(&s, p, "double_click_ms"),
        Rect::new(78, 89, 238, trackbar::HEIGHT)
    );
    assert_eq!(
        rect(&s, p, "double_click_value"),
        Rect::new(286, 68, 80, 13)
    );
    assert_eq!(rect(&s, p, CLICK_TEST), Rect::new(32, 120, 32, 32));
    assert_eq!(
        rect(&s, p, "mouse_speed_label"),
        Rect::new(32, 158, 200, 13)
    );
    assert_eq!(
        rect(&s, p, "mouse_speed_value"),
        Rect::new(286, 158, 80, 13)
    );
    assert_eq!(rect(&s, p, "mouse_slow"), Rect::new(32, 179, 44, 13));
    assert_eq!(
        rect(&s, p, "mouse_speed"),
        Rect::new(78, 173, 238, trackbar::HEIGHT)
    );
    assert_eq!(rect(&s, p, "mouse_fast"), Rect::new(322, 179, 44, 13));
    assert_eq!(rect(&s, p, "mouse_accel"), Rect::new(32, 207, 13, 13));
    assert_eq!(rect(&s, p, "mouse_middle"), Rect::new(32, 229, 13, 13));
    assert_eq!(rect(&s, p, "mouse_left_handed"), Rect::new(32, 251, 13, 13));
    assert_eq!(rect(&s, p, "wheel_group"), Rect::new(20, 292, 358, 106));
    assert_eq!(
        rect(&s, p, "mouse_scroll_label"),
        Rect::new(32, 316, 200, 13)
    );
    assert_eq!(
        rect(&s, p, "mouse_scroll_speed"),
        Rect::new(78, 337, 238, trackbar::HEIGHT)
    );
    assert_eq!(
        rect(&s, p, "mouse_scroll_value"),
        Rect::new(286, 316, 80, 13)
    );
    assert_eq!(rect(&s, p, "mouse_natural"), Rect::new(32, 368, 13, 13));
    inside_page(&s, p);
}

/// The page ends where the Keyboard page does, so it fits at 200% text.
#[test]
fn the_touchpad_page_geometry() {
    let s = built();
    let p = Page::Touchpad;
    assert_eq!(rect(&s, p, "touchpad_group"), Rect::new(20, 44, 358, 144));
    assert_eq!(rect(&s, p, "touchpad_enabled"), Rect::new(32, 66, 13, 13));
    assert_eq!(rect(&s, p, "gestures_enabled"), Rect::new(199, 66, 13, 13));
    assert_eq!(rect(&s, p, "gesture_fingers"), Rect::new(287, 62, 78, 21));
    assert_eq!(rect(&s, p, "disable_with_mouse"), Rect::new(32, 88, 13, 13));
    assert_eq!(
        rect(&s, p, "touchpad_speed"),
        Rect::new(78, 129, 238, trackbar::HEIGHT)
    );
    assert_eq!(
        rect(&s, p, "touchpad_speed_value"),
        Rect::new(286, 114, 80, 13)
    );
    assert_eq!(rect(&s, p, "touchpad_accel"), Rect::new(32, 163, 13, 13));
    assert_eq!(
        rect(&s, p, "disable_while_typing"),
        Rect::new(199, 163, 13, 13)
    );
    assert_eq!(rect(&s, p, "clicking_group"), Rect::new(20, 194, 358, 121));
    assert_eq!(rect(&s, p, "tap_to_click"), Rect::new(32, 216, 13, 13));
    assert_eq!(
        rect(&s, p, "two_finger_tap_right_click"),
        Rect::new(32, 238, 13, 13)
    );
    assert_eq!(
        rect(&s, p, "touchpad_left_handed"),
        Rect::new(32, 260, 13, 13)
    );
    assert_eq!(rect(&s, p, "click_method"), Rect::new(126, 282, 150, 21));
    assert_eq!(
        rect(&s, p, "touchpad_scroll_group"),
        Rect::new(20, 321, 358, 123)
    );
    assert_eq!(rect(&s, p, "two_finger_scroll"), Rect::new(32, 343, 13, 13));
    assert_eq!(
        rect(&s, p, "touchpad_scroll_speed"),
        Rect::new(78, 388, 238, trackbar::HEIGHT)
    );
    assert_eq!(rect(&s, p, "touchpad_natural"), Rect::new(32, 419, 13, 13));
    inside_page(&s, p);
}

/// The Touchpad group with gestures on, with them off, and with the touchpad off.
#[test]
fn the_touchpad_group_pins_its_pixels_in_every_look() {
    let pins = [
        Settings::default(),
        Settings {
            gestures_enabled: false,
            gesture_fingers: 4,
            ..Settings::default()
        },
        Settings {
            touchpad_enabled: false,
            ..Settings::default()
        },
    ]
    .map(|s| group_pins(&with(&s), Page::Touchpad, "touchpad_group"));
    check_rows(
        "touchpad_group",
        &["gestures on", "gestures off", "touchpad off"],
        &pins,
    );
}

#[test]
fn the_finger_count_greys_with_its_check_box_and_the_touchpad() {
    let lit = |s: &Settings, id| enabled_on(&with(s), Page::Touchpad, id);
    assert!(lit(&Settings::default(), "gesture_fingers"));
    let off = Settings {
        gestures_enabled: false,
        ..Settings::default()
    };
    assert!(
        !lit(&off, "gesture_fingers"),
        "unticked greys the finger count"
    );
    assert!(lit(&off, "gestures_enabled"), "the check box stays live");
    let pad_off = Settings {
        touchpad_enabled: false,
        ..Settings::default()
    };
    assert!(
        !lit(&pad_off, "gesture_fingers"),
        "the touchpad off greys it too"
    );
}

#[test]
fn the_gesture_controls_read_back_their_values() {
    let want = Settings {
        gestures_enabled: false,
        gesture_fingers: 4,
        ..Settings::default()
    };
    let s = with(&want);
    let page = &s.pages[Page::Touchpad.index()];
    assert_eq!(page.checked("gestures_enabled"), Some(false));
    assert_eq!(page.combo_selected("gesture_fingers"), Some(1));
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!((got.gestures_enabled, got.gesture_fingers), (false, 4));
}

#[test]
fn the_speed_trackbars_run_from_minus_one_to_one_in_tenths() {
    let want = Settings {
        mouse_speed: -10,
        touchpad_speed: 3,
        ..Settings::default()
    };
    let s = with(&want);
    let pos = |id: &str, p: Page| match &s.pages[p.index()].item(id).unwrap().control {
        Control::TrackBar(t) => (t.pos, t.count),
        _ => panic!("{id} is a trackbar"),
    };
    assert_eq!(pos("mouse_speed", Page::Mouse), (0, 21));
    assert_eq!(pos("touchpad_speed", Page::Touchpad), (13, 21));
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(got, want);
}

#[test]
fn two_finger_tap_follows_tap_to_click() {
    let mut s = with(&Settings::default());
    let enabled = |s: &PropSheet| enabled_on(s, Page::Touchpad, "two_finger_tap_right_click");
    assert!(enabled(&s));
    let off = Settings {
        tap_to_click: false,
        ..Settings::default()
    };
    write(&mut s, &off, &reg(), &system_layout(None, None));
    assert!(!enabled(&s));
}

#[test]
fn a_touchpad_turned_off_greys_the_rest_of_its_page() {
    let mut s = with(&Settings::default());
    let lit = |s: &PropSheet, id| enabled_on(s, Page::Touchpad, id);
    assert!(
        crate::pages::input::TOUCHPAD_CONTROLS
            .iter()
            .all(|id| lit(&s, id))
    );
    let off = Settings {
        touchpad_enabled: false,
        ..Settings::default()
    };
    write(&mut s, &off, &reg(), &system_layout(None, None));
    for id in crate::pages::input::TOUCHPAD_CONTROLS {
        assert!(!lit(&s, id), "{id} greys");
    }
    assert!(lit(&s, "touchpad_enabled"), "the switch stays live");
}

#[test]
fn the_click_method_combo_reads_back_its_value() {
    let want = Settings {
        click_method: "clickfinger".into(),
        ..Settings::default()
    };
    let s = with(&want);
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(got.click_method, "clickfinger");
}

#[test]
fn the_cursor_page_geometry() {
    let s = built();
    let p = Page::Cursor;
    assert_eq!(rect(&s, p, "cursor_group"), Rect::new(20, 44, 358, 84));
    assert_eq!(rect(&s, p, "cursor_theme"), Rect::new(92, 62, 274, 21));
    assert_eq!(rect(&s, p, "cursor_size"), Rect::new(92, 92, 110, 21));
    assert_eq!(rect(&s, p, CURSOR_PREVIEW), Rect::new(32, 160, 334, 208));
    assert_eq!(
        preview_size(Area::MIN, reprisekit::theme::TextUnits::ONE),
        (330, 204)
    );
}

#[test]
fn the_cursor_preview_grows_with_the_text() {
    let s = built();
    let preview = s.pages[Page::Cursor.index()].item(CURSOR_PREVIEW).unwrap();
    assert!(preview.grows, "the preview grows with the text");
    let u = reprisekit::theme::TextUnits::new(12, 8);
    assert_eq!(preview_size(Area::MIN, u), (495, 306));
}

#[test]
fn the_cursor_preview_and_its_group_are_cut_to_the_pointers_rows() {
    let mut s = built();
    let page = &mut s.pages[Page::Cursor.index()];
    let u = reprisekit::theme::TextUnits::ONE;
    assert_eq!(crate::pages::fit_preview(page, Area::MIN, u, 90), (330, 90));
    assert_eq!(
        rect(&s, Page::Cursor, CURSOR_PREVIEW),
        Rect::new(32, 160, 334, 94)
    );
    let group = rect(&s, Page::Cursor, "cursor_preview_group");
    assert_eq!((group.y, group.height), (138, 128));
    let page = &mut s.pages[Page::Cursor.index()];
    assert_eq!(
        crate::pages::fit_preview(page, Area::MIN, u, 900),
        preview_size(Area::MIN, u),
        "never taller than the page leaves it"
    );
}

#[test]
fn the_keyboard_model_is_picked_from_the_registrys_models_by_description() {
    let combo_texts = |sheet: &PropSheet| match &sheet.pages[Page::Keyboard.index()]
        .item(KB_MODEL)
        .unwrap()
        .control
    {
        Control::Combo(c) => c.items.iter().map(|i| i.text.clone()).collect::<Vec<_>>(),
        _ => panic!("the model combo"),
    };
    let mut sheet = with(&Settings::default());
    assert_eq!(
        combo_texts(&sheet),
        ["(Default)", "Apple Aluminium (ANSI)", "Generic 105-key PC"]
    );
    let mut got = Settings {
        kb_model: "stale".into(),
        ..Settings::default()
    };
    read_all(&sheet, &mut got);
    assert_eq!(got.kb_model, "", "(Default) reads back as no model");
    pick(&mut sheet, &mut got, Page::Keyboard, KB_MODEL, 2);
    assert_eq!(got.kb_model, "pc105", "a row writes its model's code");

    let odd = Settings {
        kb_model: "custom86".into(),
        ..Settings::default()
    };
    let sheet = with(&odd);
    assert_eq!(combo_texts(&sheet).last().unwrap(), "custom86");
    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!(got.kb_model, "custom86", "a model the registry lacks stays");
}

#[test]
fn the_model_rows_sort_ignoring_case_and_shared_descriptions_name_their_code() {
    let model = |name: &str, description: &str| reprisefs::xkb::Model {
        name: name.into(),
        description: description.into(),
    };
    let models = [
        model("logimel", "Logitech Internet 350"),
        model("pc105", "Generic 105-key PC"),
        model("emachines", "eMachines m6800 laptop"),
        model("logii350", "Logitech Internet 350"),
        model("bare", ""),
        model("kb1", "Kiosk keyboard"),
        model("kb2", "kiosk Keyboard"),
    ];
    let form = crate::pages::keyboard(Area::MIN, &models);
    let Control::Combo(c) = &form.item(KB_MODEL).unwrap().control else {
        panic!("the model combo");
    };
    let rows: Vec<(&str, Option<&str>)> = (c.items.iter())
        .map(|i| (i.text.as_str(), i.value.as_deref()))
        .collect();
    assert_eq!(
        rows,
        [
            ("(Default)", Some("")),
            ("bare", Some("bare")),
            ("eMachines m6800 laptop", Some("emachines")),
            ("Generic 105-key PC", Some("pc105")),
            ("Kiosk keyboard (kb1)", Some("kb1")),
            ("kiosk Keyboard (kb2)", Some("kb2")),
            ("Logitech Internet 350 (logii350)", Some("logii350")),
            ("Logitech Internet 350 (logimel)", Some("logimel")),
        ]
    );
}

#[test]
fn an_empty_cursor_theme_is_the_default_row() {
    let sheet = with(&Settings::default());
    let page = &sheet.pages[Page::Cursor.index()];
    assert_eq!(page.combo_selected("cursor_theme"), Some(0));
    assert_eq!(page.combo_selected("cursor_size"), Some(0));
    let mut got = Settings {
        cursor_theme: "stale".into(),
        cursor_size: 7,
        ..Settings::default()
    };
    read_all(&sheet, &mut got);
    assert_eq!(got.cursor_theme, "", "(Default) reads back as no theme");
    assert_eq!(got.cursor_size, 0, "Default reads back as size 0");
}

#[test]
fn a_cursor_theme_and_size_the_lists_lack_still_show() {
    let want = Settings {
        cursor_theme: "gone".into(),
        cursor_size: 40,
        ..Settings::default()
    };
    let mut sheet = with(&want);
    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!((got.cursor_theme.as_str(), got.cursor_size), ("gone", 40));
    let page = &mut sheet.pages[Page::Cursor.index()];
    let item = page.item_mut("cursor_size").expect("the size combo");
    let field = item.rect;
    let Control::Combo(c) = &mut item.control else {
        panic!("the size combo")
    };
    assert_eq!(c.items.len(), CURSOR_SIZES.len() + 1);
    c.toggle();
    let cm = reprisekit::controls::metrics::ControlMetrics::CLASSIC;
    let lay = reprisekit::controls::combo::layout(c, field, &cm);
    assert_eq!(
        (lay.list.height, lay.scrollbar),
        ((CURSOR_SIZES.len() as i32 + 1) * lay.row_h + 2, None),
        "the dropped list shows every size and 40 with no scrollbar"
    );
}

#[test]
fn shortcut_sheet_values_go_in_and_come_back_out() {
    let want = Settings {
        shortcut_overlay: false,
        shortcut_overlay_ms: 600,
        ..Settings::default()
    };
    let s = with(&want);
    let page = &s.pages[Page::Shortcuts.index()];
    assert_eq!(page.checked("shortcut_overlay"), Some(false));
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(
        (got.shortcut_overlay, got.shortcut_overlay_ms),
        (false, 600)
    );
}
