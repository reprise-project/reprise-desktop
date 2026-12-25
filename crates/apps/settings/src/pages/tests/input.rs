use super::*;
use crate::model::{COMPOSE_KEY, CURSOR_SIZES};
use reprisebus::locale::Keyboard;

#[test]
fn the_shortcuts_group_pins_its_pixels_in_every_look() {
    let pins = [
        Settings::default(),
        Settings { key_shortcuts: false, high_contrast_shortcut: false, ..Settings::default() },
    ]
    .map(|s| group_pins(&with(&s), Page::TextKeys, "shortcuts_group"));
    check_rows("shortcuts_group", &["on", "off"], &pins);
}

#[test]
fn the_mouse_keys_group_pins_its_pixels_in_every_look() {
    let pins = [
        Settings { mouse_keys: true, mouse_keys_num_lock: true, ..Settings::default() },
        Settings { mouse_keys: false, ..Settings::default() },
    ]
    .map(|s| group_pins(&with(&s), Page::PointerAlerts, "mouse_keys_group"));
    check_rows("mouse_keys_group", &["on", "off"], &pins);
}

/// Runs in a child of its own: the separators are read once.
#[test]
fn the_key_delays_take_the_locales_decimal_separator() {
    const NAME: &str = "pages::tests::input::the_key_delays_take_the_locales_decimal_separator";
    if std::env::var_os("REPRISE_LOCALE_DIR").is_some() {
        let s =
            with(&Settings { slow_keys_delay: 15, bounce_keys_delay: 3, ..Settings::default() });
        assert_eq!(lines(&s, Page::TextKeys, "slow_delay_value"), ["1,5 seconds"]);
        assert_eq!(lines(&s, Page::TextKeys, "bounce_delay_value"), ["0,3 seconds"]);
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
    assert!(out.status.success() && text.contains("1 passed"), "the child failed:\n{text}");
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
        (Page::Touchpad, "touchpad_scroll_speed", "touchpad_scroll_value"),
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
fn the_grayscale_filter_takes_no_intensity() {
    let mut s = built();
    for (color_filter, lit) in [("tritanopia", true), ("grayscale", false)] {
        follow(&mut s, &Settings { color_filter: color_filter.into(), ..Settings::default() });
        for id in ["color_filter_intensity", "cf_intensity_value"] {
            assert_eq!(enabled_on(&s, Page::MagnifierFilters, id), lit, "{id}: {color_filter}");
        }
    }
}

#[test]
fn the_color_filter_preview_draws_the_pending_filter() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let at = Page::MagnifierFilters.index();
    let mut want = Settings { color_filter: "grayscale".into(), ..Settings::default() };
    let mut s = with(&want);
    let r = s.on_page(crate::magnifierpage::preview_rect(Area::MIN));
    let pixel = |s: &PropSheet, x: i32, y: i32| {
        let mut c = Canvas::new(s.size.0 as u32, s.size.1 as u32);
        form::draw(&mut c, &text, &Theme::default().paint(), &s.pages[at], false, px);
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
fn the_shortcut_columns_leave_the_scrollbar_its_room() {
    use reprisekit::controls::metrics::ControlMetrics;
    // The default list is longer than its box, so the vertical bar is up.
    for (scroll, action) in [(16, 194), (17, 193)] {
        let cm = ControlMetrics { scroll, ..ControlMetrics::CLASSIC };
        let mut full = new_shortcut_list();
        fill_shortcuts(&mut full, &Settings::default(), &[], &|a| a.into());
        fit_shortcut_columns(&mut full, &cm, shortcuts(Area::MIN));
        assert_eq!(full.columns[1].width, action);
        let lay = listview::layout(&full, shortcuts(Area::MIN), &cm);
        assert!(lay.scrollbar.is_some());
        assert!(lay.hscroll.is_none(), "no horizontal bar at {scroll}");
    }
}

#[test]
fn the_layouts_list_names_each_layout_and_its_buttons_follow_it() {
    let two = Settings { kb_layout: "us,hu".into(), ..Settings::default() };
    let mut s = with(&two);
    let rows =
        |s: &PropSheet| match &s.pages[Page::Keyboard.index()].item(KB_LAYOUTS).unwrap().control {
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
    let four = Settings { kb_layout: "us,hu,de,fr".into(), ..Settings::default() };
    fill_layouts(&mut s, &four, &reg(), &system_layout(None, None), None);
    assert!(!enabled(&s, KB_ADD), "four is the most");
    assert_eq!(rows(&s)[2], "de", "an unknown code shows as itself");
}

/// What an empty list gives with `layout` and `variant` from localed.
fn localed(layout: &str, variant: &str) -> Vec<(String, String)> {
    let k = Keyboard { layout: layout.into(), variant: variant.into(), ..Keyboard::default() };
    system_layout(None, Some(&k))
}

#[test]
fn an_empty_layout_list_shows_the_layout_in_use_greyed() {
    let pair = |l: &str, v: &str| (l.to_string(), v.to_string());
    let hu = localed("hu,us", "qwerty,");
    assert_eq!(system_layout(None, None), [pair("us", "")]);
    assert_eq!(hu, [pair("hu", "qwerty"), pair("us", "")]);
    let k = Keyboard { layout: "hu".into(), ..Keyboard::default() };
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
        (&["English (US) (system default)".to_string()][..], &[true][..], None)
    );
    if let Some(Control::ListBox { list, .. }) =
        s.pages[Page::Keyboard.index()].item_mut(KB_LAYOUTS).map(|i| &mut i.control)
    {
        list.selected = Some(0);
    }
    follow(&mut s, &Settings::default());
    assert!(!enabled_on(&s, Page::Keyboard, KB_REMOVE), "nothing to remove");
    assert!(!enabled_on(&s, Page::Keyboard, KB_UP), "nothing to move");
    assert!(!enabled_on(&s, Page::Keyboard, KB_DOWN), "nothing to move");
    fill_layouts(&mut s, &Settings::default(), &reg(), &localed("hu", ""), None);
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
fn the_switch_note_follows_the_next_layout_keys() {
    let mut s = built();
    assert_eq!(lines(&s, Page::Keyboard, KB_SWITCH_NOTE), ["Shift+Left Alt switches them."]);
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
    assert_eq!(lines(&s, Page::Keyboard, KB_SWITCH_NOTE), ["No key switches them."]);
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
    assert_eq!(lv.rows[2].cells, vec!["Shift+Left Alt", "Next keyboard layout"]);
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
    assert_eq!(got.kb_options, "grp:alt_shift_toggle,compose:ralt,ctrl:nocaps");
    assert_eq!(
        rows(&s, p, KB_COMPOSE).0.len(),
        COMPOSE_KEY.rows.len(),
        "the id's own row goes once it is replaced"
    );
    let edit = |s: &PropSheet| match &s.pages[p.index()].item("kb_options").unwrap().control {
        Control::Edit { edit, .. } => edit.text().to_string(),
        _ => panic!("kb_options is an edit"),
    };
    assert_eq!(edit(&s), got.kb_options, "the Options field follows the picks");
    if let Some(Control::Edit { edit, .. }) =
        s.pages[p.index()].item_mut("kb_options").map(|i| &mut i.control)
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
fn the_touchpad_group_pins_its_pixels_in_every_look() {
    let pins = [
        Settings::default(),
        Settings { gestures_enabled: false, gesture_fingers: 4, ..Settings::default() },
        Settings { touchpad_enabled: false, ..Settings::default() },
    ]
    .map(|s| group_pins(&with(&s), Page::Touchpad, "touchpad_group"));
    check_rows("touchpad_group", &["gestures on", "gestures off", "touchpad off"], &pins);
}

#[test]
fn the_speed_trackbars_run_from_minus_one_to_one_in_tenths() {
    let want = Settings { mouse_speed: -10, touchpad_speed: 3, ..Settings::default() };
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
    assert_eq!(rect(&s, Page::Cursor, CURSOR_PREVIEW), Rect::new(32, 160, 334, 94));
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
    assert_eq!(combo_texts(&sheet), ["(Default)", "Apple Aluminium (ANSI)", "Generic 105-key PC"]);
    let mut got = Settings { kb_model: "stale".into(), ..Settings::default() };
    read_all(&sheet, &mut got);
    assert_eq!(got.kb_model, "", "(Default) reads back as no model");
    pick(&mut sheet, &mut got, Page::Keyboard, KB_MODEL, 2);
    assert_eq!(got.kb_model, "pc105", "a row writes its model's code");

    let odd = Settings { kb_model: "custom86".into(), ..Settings::default() };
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
    let rows: Vec<(&str, Option<&str>)> =
        (c.items.iter()).map(|i| (i.text.as_str(), i.value.as_deref())).collect();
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
    let mut got = Settings { cursor_theme: "stale".into(), cursor_size: 7, ..Settings::default() };
    read_all(&sheet, &mut got);
    assert_eq!(got.cursor_theme, "", "(Default) reads back as no theme");
    assert_eq!(got.cursor_size, 0, "Default reads back as size 0");
}

#[test]
fn a_cursor_theme_and_size_the_lists_lack_still_show() {
    let want = Settings { cursor_theme: "gone".into(), cursor_size: 40, ..Settings::default() };
    let mut sheet = with(&want);
    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!((got.cursor_theme.as_str(), got.cursor_size), ("gone", 40));
    let page = &mut sheet.pages[Page::Cursor.index()];
    let item = page.item_mut("cursor_size").expect("the size combo");
    let field = item.rect;
    let Control::Combo(c) = &mut item.control else { panic!("the size combo") };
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
