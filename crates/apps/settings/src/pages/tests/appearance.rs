use super::*;

#[test]
fn the_appearance_page_geometry() {
    let s = built();
    let p = Page::Appearance;
    assert_eq!(
        rect(&s, p, appearancepage::SAMPLE),
        Rect::new(24, 44, 350, 188)
    );
    assert_eq!(rect(&s, p, "face_label"), Rect::new(20, 235, 52, 13));
    assert_eq!(
        rect(&s, p, appearancepage::FACE_LIGHT),
        Rect::new(76, 235, 12, 12)
    );
    assert_eq!(
        rect(&s, p, appearancepage::FACE_DARK),
        Rect::new(136, 235, 12, 12)
    );
    assert_eq!(rect(&s, p, "interface_label"), Rect::new(20, 252, 196, 13));
    assert_eq!(rect(&s, p, "interface"), Rect::new(20, 268, 196, 21));
    assert_eq!(rect(&s, p, "scheme_label"), Rect::new(20, 298, 196, 13));
    assert_eq!(
        rect(&s, p, appearancepage::CLASSIC_SCHEME),
        Rect::new(20, 314, 196, 21)
    );
    assert_eq!(rect(&s, p, "mode_label"), Rect::new(232, 252, 146, 13));
    assert_eq!(rect(&s, p, "mode"), Rect::new(232, 268, 146, 21));
    assert_eq!(
        rect(&s, p, "dark_hours_label"),
        Rect::new(232, 298, 146, 13)
    );
    assert_eq!(rect(&s, p, "dark_from"), Rect::new(232, 314, 62, 20));
    assert_eq!(rect(&s, p, "dark_to"), Rect::new(316, 314, 62, 20));
    assert_eq!(
        rect(&s, p, "dark_scheme_label"),
        Rect::new(20, 344, 196, 13)
    );
    assert_eq!(
        rect(&s, p, appearancepage::DARK_SCHEME),
        Rect::new(20, 360, 196, 21)
    );
    inside_page(&s, p);
    let b = under("blue");
    assert_eq!(rect(&b, p, "mode"), Rect::new(232, 268, 146, 21));
    assert_eq!(rect(&b, p, "dark_from"), Rect::new(232, 314, 62, 20));
    assert!(
        b.pages[p.index()]
            .item(appearancepage::DARK_SCHEME)
            .is_none()
    );
    inside_page(&b, p);
    let g = under("glass");
    assert_eq!(
        rect(&g, p, appearancepage::GLASS_COLOR),
        Rect::new(20, 314, 90, 21)
    );
    assert_eq!(rect(&g, p, "style_label"), Rect::new(126, 298, 90, 13));
    assert_eq!(rect(&g, p, "glass_style"), Rect::new(126, 314, 90, 21));
    assert_eq!(rect(&g, p, "material_label"), Rect::new(20, 344, 90, 13));
    assert_eq!(rect(&g, p, "glass_material"), Rect::new(20, 360, 90, 21));
    assert_eq!(rect(&g, p, "frame_label"), Rect::new(126, 344, 90, 13));
    assert_eq!(rect(&g, p, "glass_frame"), Rect::new(126, 360, 90, 21));
    assert_eq!(
        rect(&g, p, "glass_transparency"),
        Rect::new(20, 390, 13, 13)
    );
    assert_eq!(rect(&g, p, "glass_fast_drag"), Rect::new(20, 410, 13, 13));
    assert_eq!(rect(&g, p, "glass_blur_frames"), Rect::new(20, 430, 13, 13));
    assert_eq!(rect(&g, p, "glass_opaque_max"), Rect::new(20, 450, 13, 13));
    assert_eq!(rect(&g, p, "glass_streaks"), Rect::new(232, 390, 13, 13));
    assert_eq!(rect(&g, p, "intensity_label"), Rect::new(232, 298, 146, 13));
    assert_eq!(rect(&g, p, "glass_intensity"), Rect::new(232, 314, 146, 26));
    assert_eq!(rect(&g, p, "blur_label"), Rect::new(232, 344, 146, 13));
    assert_eq!(rect(&g, p, "glass_blur"), Rect::new(232, 360, 146, 26));
    inside_page(&g, p);
}

#[test]
fn every_look_shows_the_mode_combo_right_of_the_interface_combo() {
    let p = Page::Appearance;
    for i in ["classic", "blue", "glass"] {
        assert_eq!(rect(&under(i), p, "mode").x, 232, "{i}");
    }
}

#[test]
fn the_classic_dark_scheme_lists_the_dark_schemes_and_greys_under_light() {
    let p = Page::Appearance;
    let mut got = Settings::default();
    let mut s = with(&got);
    let (names, at) = rows(&s, p, appearancepage::DARK_SCHEME);
    assert_eq!(names[at], "One Dark", "the default shows picked");
    assert!(
        names
            .iter()
            .all(|n| { reprisekit::schemes::scheme(n).is_some_and(|c| c.is_dark()) })
    );
    assert!(names.contains(&"Nord".to_string()) && !names.contains(&"Brick".to_string()));
    assert!(
        !enabled_on(&s, p, appearancepage::DARK_SCHEME),
        "greyed under Light"
    );
    pick(&mut s, &mut got, p, "mode", 1);
    assert!(enabled_on(&s, p, appearancepage::DARK_SCHEME));
    let nord = names.iter().position(|n| n == "Nord").unwrap();
    pick(&mut s, &mut got, p, appearancepage::DARK_SCHEME, nord);
    assert_eq!(got.dark_color_scheme, "Nord");
    assert_eq!(
        appearancepage::theme(&got).colors,
        reprisekit::schemes::scheme("Nord").unwrap(),
        "the sample wears it in dark mode"
    );
}

#[test]
fn a_classic_high_contrast_scheme_shows_in_dark_mode_and_greys_the_dark_scheme() {
    let p = Page::Appearance;
    let got = Settings {
        mode: "dark".into(),
        color_scheme: "High Contrast #1".into(),
        ..Settings::default()
    };
    let s = with(&got);
    assert_eq!(
        appearancepage::theme(&got).colors,
        reprisekit::schemes::scheme("High Contrast #1").unwrap(),
        "the sample wears it in dark mode"
    );
    assert!(
        !enabled_on(&s, p, appearancepage::DARK_SCHEME),
        "the dark scheme is greyed"
    );
}

#[test]
fn the_mode_combo_offers_the_schedules_and_the_hours_grey_unless_picked() {
    let p = Page::Appearance;
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    assert_eq!(
        rows(&s, p, "mode"),
        (
            vec![
                "Light".to_string(),
                "Dark".into(),
                "Dark at night".into(),
                "Dark at set hours".into()
            ],
            0
        )
    );
    for id in appearancepage::DARK_HOURS {
        assert!(!enabled_on(&s, p, id), "{id} greys under Light");
    }
    pick(&mut s, &mut got, p, "mode", 2);
    assert_eq!(got.mode, "night");
    assert!(!enabled_on(&s, p, "dark_from"));
    pick(&mut s, &mut got, p, "mode", 3);
    assert_eq!(got.mode, "hours");
    for id in appearancepage::DARK_HOURS {
        assert!(enabled_on(&s, p, id), "{id} comes back under set hours");
    }
    assert_eq!(
        rect(&s, p, "dark_hours_label"),
        Rect::new(232, 410, 146, 13)
    );
    assert_eq!(rect(&s, p, "dark_from"), Rect::new(232, 426, 62, 20));
    assert_eq!(rect(&s, p, "dark_to"), Rect::new(316, 426, 62, 20));
    inside_page(&s, p);
    if let Some(Control::Time(tf)) = s.pages[p.index()]
        .item_mut("dark_from")
        .map(|i| &mut i.control)
    {
        tf.set(21, 30, 0);
    }
    read_one(&s, "dark_from", &mut got);
    assert_eq!(
        (got.dark_from.as_str(), got.dark_to.as_str()),
        ("21:30", "07:00")
    );
}

#[test]
fn the_dark_hours_row_pins_its_pixels_in_every_look() {
    let s = Settings {
        interface: "glass".into(),
        mode: "hours".into(),
        ..Settings::default()
    };
    let mut f = appearancepage::page(&s, Area::MIN);
    write_form(&mut f, &s);
    // The sample's Glass captions take a test font, as their own face is the machine's.
    if let Some(Control::Sample { theme, .. }) =
        f.item_mut(appearancepage::SAMPLE).map(|i| &mut i.control)
        && let reprisekit::look::Look::Styled(style) = &mut theme.look
    {
        std::sync::Arc::make_mut(style).caption_text.family = vec!["Tahoma".into()];
    }
    let row = Rect::new(232, 410, 146, 36);
    let on = row_pins(&f, row);
    for id in appearancepage::DARK_HOURS {
        f.set_enabled(id, false);
    }
    let greyed = row_pins(&f, row);
    check_rows("dark_hours_row", &["set hours", "greyed"], &[on, greyed]);
}

#[test]
fn the_preview_row_pins_its_pixels_in_every_look() {
    let s = Settings::default();
    let mut f = appearancepage::page(&s, Area::MIN);
    write_form(&mut f, &s);
    let row = Rect::new(20, 233, 160, 18);
    let light = row_pins(&f, row);
    f.set_check(appearancepage::FACE_LIGHT, false);
    f.set_check(appearancepage::FACE_DARK, true);
    let dark = row_pins(&f, row);
    let dark_2 = row_pins_at(&f, row, 2);
    check_rows(
        "preview_row",
        &["light", "dark", "dark at scale 2"],
        &[light, dark, dark_2],
    );
}

#[test]
fn the_preview_radios_start_on_the_modes_face_and_write_no_key() {
    let p = Page::Appearance;
    for (mode, dark) in [("light", false), ("dark", true)] {
        let mut got = Settings {
            mode: mode.into(),
            ..Settings::default()
        };
        let s = with(&got);
        let f = &s.pages[p.index()];
        assert_eq!(f.checked(appearancepage::FACE_DARK), Some(dark), "{mode}");
        assert_eq!(f.checked(appearancepage::FACE_LIGHT), Some(!dark), "{mode}");
        let before = got.clone();
        read_one(&s, appearancepage::FACE_DARK, &mut got);
        read_one(&s, appearancepage::FACE_LIGHT, &mut got);
        assert_eq!(got, before, "{mode}: no key holds the preview");
    }
}

#[test]
fn a_reader_hears_the_preview_radios_as_the_preview() {
    use reprisekit::access::{self, Tree, accesskit::Role};
    let s = Settings::default();
    let mut f = appearancepage::page(&s, Area::MIN);
    write_form(&mut f, &s);
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    f.drawn_with(&theme.paint());
    let mut tree = Tree::window("Settings", (600, 500));
    f.access(&mut tree, access::ROOT, &text, theme.fonts.size_px);
    for name in ["Preview light", "Preview dark"] {
        assert!(tree.find(Role::RadioButton, name).is_some(), "{name}");
    }
    for bare in ["Light", "Dark"] {
        assert_eq!(tree.find(Role::RadioButton, bare), None, "{bare}");
    }
}

#[test]
fn a_reader_hears_the_picked_scheme_and_the_intensity() {
    use reprisekit::access::{self, Tree, accesskit::Role};
    let s = Settings {
        interface: "glass".into(),
        glass_intensity: 30,
        ..Settings::default()
    };
    let mut f = appearancepage::page(&s, Area::MIN);
    write_form(&mut f, &s);
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    f.drawn_with(&theme.paint());
    let mut tree = Tree::window("Settings", (600, 500));
    f.access(&mut tree, access::ROOT, &text, theme.fonts.size_px);
    let node = |role, name: &str| {
        let (_, n) = (tree.nodes())
            .find(|(_, n)| n.role() == role && tree.name_of(n).as_deref() == Some(name))
            .unwrap_or_else(|| panic!("{name}"));
        n.clone()
    };
    let scheme = node(Role::ComboBox, "Color scheme:");
    let list = tree.get(scheme.children()[0]).unwrap();
    let picked = (list.children().iter())
        .filter_map(|&c| tree.get(c))
        .find(|o| o.is_selected() == Some(true))
        .and_then(|o| o.label())
        .expect("a picked row");
    assert_eq!(scheme.value(), Some(picked));
    let intensity = node(Role::Slider, "Color intensity:");
    assert_eq!(intensity.numeric_value(), Some(30.0));
    assert_eq!(intensity.max_numeric_value(), Some(100.0));
}

#[test]
fn glass_material_and_frame_combos_write_their_keys() {
    let p = Page::Appearance;
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    assert_eq!(
        rows(&s, p, "glass_material"),
        (vec!["Frosted".into(), "Smoked".into(), "Molten".into()], 0)
    );
    assert_eq!(
        rows(&s, p, "glass_frame"),
        (vec!["Rounded".into(), "Square".into()], 0)
    );
    pick(&mut s, &mut got, p, "glass_material", 1);
    pick(&mut s, &mut got, p, "glass_frame", 1);
    assert_eq!(
        (got.glass_material.as_str(), got.glass_frame.as_str()),
        ("smoked", "square")
    );
    let g = appearancepage::glass(&got);
    assert_eq!(
        (g.material, g.frame),
        (
            reprisekit::glass::Material::Smoked,
            reprisekit::glass::Frame::Square
        ),
        "the sample draws with them"
    );
}

#[test]
fn the_style_combo_writes_glass_style() {
    let p = Page::Appearance;
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    assert_eq!(
        rows(&s, p, "glass_style"),
        (vec!["Glass".into(), "Glass: Onyx".into()], 0)
    );
    pick(&mut s, &mut got, p, "glass_style", 1);
    assert_eq!(got.glass_style, "onyx");
    assert_eq!(
        appearancepage::glass(&got).style,
        reprisekit::glass::Style::Onyx,
        "the sample draws with it"
    );
}

#[test]
fn glass_notification_combo_writes_its_key() {
    let p = Page::Notifications;
    let mut got = Settings {
        interface: "glass".into(),
        glass_notification_style: "unlisted".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    assert_eq!(
        rows(&s, p, "glass_notification_style").0[..3],
        ["Lozenge", "Halo", "Droplet"]
    );
    pick(&mut s, &mut got, p, "glass_notification_style", 0);
    assert_eq!(got.glass_notification_style, "lozenge");
    pick(&mut s, &mut got, p, "glass_notification_style", 1);
    assert_eq!(got.glass_notification_style, "halo");
    pick(&mut s, &mut got, p, "glass_notification_style", 2);
    assert_eq!(got.glass_notification_style, "droplet");
}

#[test]
fn the_glass_rows_show_under_glass_only() {
    let glass_rows = [
        "glass_material",
        "glass_frame",
        "glass_transparency",
        "glass_fast_drag",
        "glass_blur_frames",
        "glass_opaque_max",
        "glass_intensity",
        "glass_blur",
        "glass_streaks",
        "glass_style",
    ];
    let p = Page::Appearance;
    for i in ["classic", "blue"] {
        let s = under(i);
        for id in glass_rows {
            assert!(s.pages[p.index()].item(id).is_none(), "{id} under {i}");
        }
    }
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    assert!(
        glass_rows
            .iter()
            .all(|id| s.pages[p.index()].item(id).is_some())
    );
    // The interface moves: the page is rebuilt for Blue, the focus staying on the combo.
    s.pages[p.index()].focus_id("interface");
    pick(&mut s, &mut got, p, "interface", 1);
    assert_eq!(got.interface, "blue");
    assert!(
        s.pages[p.index()]
            .item(appearancepage::GLASS_COLOR)
            .is_none()
    );
    assert_eq!(
        rows(&s, p, appearancepage::BLUE_SCHEME).0,
        [
            "Blue",
            "Olive Green",
            "Silver",
            "Slate",
            "Sapphire",
            "Obsidian",
            "Ember",
            "Cobalt",
            "Carbon",
            "Steel"
        ]
    );
    assert!(
        glass_rows
            .iter()
            .all(|id| s.pages[p.index()].item(id).is_none())
    );
    let focused = |s: &PropSheet| {
        let form = &s.pages[p.index()];
        form.focus().map(|f| form.items[f].id)
    };
    assert_eq!(
        focused(&s),
        Some("interface"),
        "the rebuild keeps the focus"
    );
    // A revert moves the interface under the scheme combo: the focus goes to the new interface's.
    s.pages[p.index()].focus_id(appearancepage::BLUE_SCHEME);
    got.interface = "glass".into();
    follow(&mut s, &got);
    assert_eq!(focused(&s), Some(appearancepage::GLASS_COLOR));
}

#[test]
fn the_scheme_list_is_the_interfaces_own() {
    let p = Page::Appearance;
    let (classic, at) = rows(&built(), p, appearancepage::CLASSIC_SCHEME);
    assert_eq!(
        classic[at],
        appearancepage::classic_default(),
        "no key: the default row"
    );
    let mut got = Settings::default();
    let mut s = with(&got);
    let brick = classic
        .iter()
        .position(|n| n == "Brick")
        .expect("Brick is a Classic scheme");
    pick(&mut s, &mut got, p, appearancepage::CLASSIC_SCHEME, brick);
    assert_eq!(got.color_scheme, "Brick");
    let standard = classic
        .iter()
        .position(|n| n == appearancepage::classic_default())
        .unwrap();
    pick(
        &mut s,
        &mut got,
        p,
        appearancepage::CLASSIC_SCHEME,
        standard,
    );
    assert_eq!(got.color_scheme, "", "the default row writes no key");
    let (glass, at) = rows(&under("glass"), p, appearancepage::GLASS_COLOR);
    assert_eq!(
        glass.len(),
        reprisekit::glass::swatch_names().count() + 1,
        "a swatch row each, then Custom..."
    );
    assert_eq!(glass.last(), Some(&appearancepage::custom_row()));
    assert_eq!((glass[0].as_str(), at), ("Sky", 0));
    let named: Vec<String> = reprisekit::glass::swatch_names()
        .map(|n| n[..1].to_uppercase() + &n[1..])
        .collect();
    assert_eq!(
        glass[..named.len()],
        named[..],
        "each swatch row is its name capitalised"
    );
    let (blue, _) = rows(&under("blue"), p, appearancepage::BLUE_SCHEME);
    let named: Vec<&str> = reprisekit::blue::Variant::ALL
        .iter()
        .map(|v| v.name())
        .collect();
    assert_eq!(blue, named, "each Blue row reads as its variant's name");
}

#[test]
fn high_contrast_schemes_follow_the_others() {
    let s = built();
    let (rows, _) = rows(&s, Page::Appearance, appearancepage::CLASSIC_SCHEME);
    let n = rows.len();
    assert_eq!(
        &rows[n - 4..],
        [
            "High Contrast #1",
            "High Contrast #2",
            "High Contrast Black",
            "High Contrast White"
        ]
    );
    let rest: Vec<&str> = reprisekit::schemes::names()
        .filter(|n| !n.starts_with("High Contrast"))
        .collect();
    assert_eq!(&rows[..n - 4], rest.as_slice());
}

#[test]
fn a_custom_glass_colour_keeps_its_row() {
    let p = Page::Appearance;
    let mut got =
        crate::model::load("[appearance]\ninterface = \"glass\"\n[glass]\ncolor = \"#102030\"\n");
    let mut s = with(&got);
    let (list, at) = rows(&s, p, appearancepage::GLASS_COLOR);
    assert_eq!(
        (list.last().cloned(), at),
        (Some(appearancepage::custom_row()), list.len() - 1)
    );
    let untouched = got.clone();
    read_one(&s, "interface", &mut got);
    assert_eq!(got, untouched, "an untouched sheet writes nothing");
    pick(&mut s, &mut got, p, appearancepage::GLASS_COLOR, 3);
    assert_eq!(got.glass_color, "leaf");
    assert_eq!(
        rows(&s, p, appearancepage::GLASS_COLOR).0.len(),
        list.len(),
        "Custom stays"
    );
    pick(
        &mut s,
        &mut got,
        p,
        appearancepage::GLASS_COLOR,
        list.len() - 1,
    );
    assert_eq!(got.glass_color, "#102030");
}

#[test]
fn the_backdrop_rows_grey_without_transparency() {
    let p = Page::Appearance;
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    let rows = [
        "glass_fast_drag",
        "glass_blur_frames",
        "glass_streaks",
        "blur_label",
        "glass_blur",
    ];
    for id in rows {
        assert!(enabled_on(&s, p, id), "{id}");
    }
    tick(&mut s, &mut got, p, "glass_transparency", false);
    assert!(!got.glass_transparency);
    for id in rows {
        assert!(
            !enabled_on(&s, p, id),
            "opaque glass has no backdrop for {id}"
        );
    }
}

#[test]
fn the_opaque_when_maximized_row_greys_without_transparency_except_under_onyx() {
    let p = Page::Appearance;
    let mut got = Settings {
        interface: "glass".into(),
        glass_transparency: false,
        ..Settings::default()
    };
    let mut s = with(&got);
    assert!(!enabled_on(&s, p, "glass_opaque_max"), "Glass, opaque");
    tick(&mut s, &mut got, p, "glass_transparency", true);
    assert!(enabled_on(&s, p, "glass_opaque_max"), "Glass, transparent");
    got.glass_transparency = false;
    got.glass_style = "onyx".into();
    follow(&mut s, &got);
    assert!(
        enabled_on(&s, p, "glass_opaque_max"),
        "Onyx's maximized band follows the box without transparency"
    );
}

#[test]
fn the_reflections_grey_on_smoked_and_molten_glass() {
    let p = Page::Appearance;
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    for (row, on) in [(1, false), (2, false), (0, true)] {
        pick(&mut s, &mut got, p, "glass_material", row);
        assert_eq!(
            enabled_on(&s, p, "glass_streaks"),
            on,
            "{} glass",
            got.glass_material
        );
        assert!(enabled_on(&s, p, "glass_blur"), "{}", got.glass_material);
    }
}

#[test]
fn the_blur_trackbar_starts_at_blur_1() {
    let p = Page::Appearance;
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    let Some(Control::TrackBar(t)) = s.pages[p.index()].item("glass_blur").map(|i| &i.control)
    else {
        panic!("a blur trackbar");
    };
    assert_eq!((t.pos, t.count), (1, 5), "the default blur 2 of 1..5");
    if let Some(Control::TrackBar(t)) = s.pages[p.index()]
        .item_mut("glass_blur")
        .map(|i| &mut i.control)
    {
        t.set(0);
    }
    read_one(&s, "glass_blur", &mut got);
    assert_eq!(got.glass_blur, 1, "the leftmost position is blur 1");
}

#[test]
fn the_start_button_glow_trackbar_writes_orb_glow() {
    let p = Page::Taskbar;
    let mut got = Settings {
        interface: "glass".into(),
        glass_orb_glow: 70,
        ..Settings::default()
    };
    let mut s = with(&got);
    let Some(Control::TrackBar(t)) = s.pages[p.index()]
        .item("glass_orb_glow")
        .map(|i| &i.control)
    else {
        panic!("a Start button glow trackbar");
    };
    assert_eq!((t.pos, t.count), (70, 101), "70 of 0..100");
    for v in [0, 50, 100] {
        if let Some(Control::TrackBar(t)) = s.pages[p.index()]
            .item_mut("glass_orb_glow")
            .map(|i| &mut i.control)
        {
            t.set(v);
        }
        read_one(&s, "glass_orb_glow", &mut got);
        assert_eq!(got.glass_orb_glow, v as i64);
        let base = "[appearance]\ninterface = \"glass\"\n";
        let text = crate::model::save(base, &got, &crate::model::load(base)).unwrap();
        assert_eq!(crate::model::load(&text).glass_orb_glow, v as i64, "{text}");
    }
}

/// The sample follows the glass colour, intensity and transparency: its look
/// is the pending `[glass]`'s style, and a redraw shows the new colour.
#[test]
fn the_sample_follows_the_glass_settings() {
    use reprisekit::glass;
    use reprisekit::look::Look;
    use std::sync::Arc;
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let p = Page::Appearance;
    let draw = |s: &PropSheet| {
        let mut c = Canvas::new(s.size.0 as u32, s.size.1 as u32);
        form::draw(
            &mut c,
            &text,
            &Theme::default().paint(),
            &s.pages[p.index()],
            false,
            px,
        );
        c
    };
    let drawn_in_pending = |s: &PropSheet, got: &Settings| match &s.pages[p.index()]
        .item(appearancepage::SAMPLE)
        .unwrap()
        .control
    {
        Control::Sample {
            theme: Theme {
                look: Look::Styled(a),
                ..
            },
            ..
        } => Arc::ptr_eq(a, &glass::style(&appearancepage::glass(got))),
        _ => panic!("a Glass sample"),
    };
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    let before = draw(&s);
    pick(&mut s, &mut got, p, appearancepage::GLASS_COLOR, 3);
    assert_eq!(got.glass_color, "leaf");
    assert!(drawn_in_pending(&s, &got), "the colour");
    assert_ne!(
        draw(&s).pixels,
        before.pixels,
        "a redraw shows the leaf glass"
    );
    if let Some(Control::TrackBar(t)) = s.pages[p.index()]
        .item_mut("glass_intensity")
        .map(|i| &mut i.control)
    {
        t.set(80);
    }
    read_one(&s, "glass_intensity", &mut got);
    follow(&mut s, &got);
    assert_eq!(got.glass_intensity, 80);
    assert!(drawn_in_pending(&s, &got), "the intensity");
    tick(&mut s, &mut got, p, "glass_transparency", false);
    assert!(drawn_in_pending(&s, &got), "the transparency");
}

#[test]
fn a_glass_sample_lies_on_the_wallpaper_the_desktop_will_show() {
    let p = Page::Appearance;
    let desktop = |s: &PropSheet| match &s.pages[p.index()]
        .item(appearancepage::SAMPLE)
        .unwrap()
        .control
    {
        Control::Sample { desktop, .. } => desktop.map(|b| b.to_string()),
        _ => panic!("the sample"),
    };
    let mut got = Settings {
        interface: "glass".into(),
        glass_color: "ruby".into(),
        ..Settings::for_interface("glass")
    };
    let mut s = with(&got);
    let flow = crate::backgroundpage::builtin(&got.wallpaper).expect("Glass's own wallpaper");
    let ruby = reprisekit::interfaces::resolve_wallpaper(flow, &appearancepage::glass(&got));
    assert_eq!(
        desktop(&s),
        Some(ruby.to_string()),
        "light, in the ruby glass"
    );
    got.glass_color = "leaf".into();
    follow(&mut s, &got);
    let leaf = desktop(&s).expect("the leaf picture");
    assert_ne!(leaf, ruby.to_string(), "a new colour, a new picture");
    got.mode = "dark".into();
    appearancepage::show_mode_face(&mut s, &got);
    assert_eq!(desktop(&s).as_deref(), Some("flow/night"), "dark");
    got.wallpaper = "/w/a.jpg".into();
    follow(&mut s, &got);
    assert_eq!(desktop(&s), None, "a picture leaves the desktop colour");
    got.wallpaper = flow.uri();
    got.color_scheme = "High Contrast Black".into();
    follow(&mut s, &got);
    assert_eq!(
        desktop(&s),
        None,
        "High Contrast keeps its desktop colour under an image set explicitly"
    );
    got.color_scheme = String::new();
    got.interface = "classic".into();
    follow(&mut s, &got);
    assert_eq!(desktop(&s), None, "Classic keeps its desktop colour");
}

#[test]
fn a_blue_sample_lies_on_the_built_in_the_desktop_will_show() {
    let p = Page::Appearance;
    let desktop = |s: &PropSheet| match &s.pages[p.index()]
        .item(appearancepage::SAMPLE)
        .unwrap()
        .control
    {
        Control::Sample { desktop, .. } => desktop.map(|b| b.to_string()),
        _ => panic!("the sample"),
    };
    let mut got = Settings {
        interface: "blue".into(),
        ..Settings::for_interface("blue")
    };
    let mut s = with(&got);
    assert_eq!(
        desktop(&s).as_deref(),
        Some("tarn/blue"),
        "light, on Blue's own wallpaper"
    );
    got.mode = "dark".into();
    appearancepage::show_mode_face(&mut s, &got);
    assert_eq!(desktop(&s).as_deref(), Some("tarn/night"), "dark");
    got.wallpaper = "reprise:terraces/harvest".into();
    follow(&mut s, &got);
    assert_eq!(
        desktop(&s).as_deref(),
        Some("terraces/harvest"),
        "a picked built-in"
    );
    got.slideshow = "/w".into();
    follow(&mut s, &got);
    assert_eq!(desktop(&s), None, "a slideshow keeps the desktop colour");
    got.slideshow = String::new();
    got.wallpaper = "/w/a.jpg".into();
    follow(&mut s, &got);
    assert_eq!(desktop(&s), None, "a picture keeps the desktop colour");
}

#[test]
fn the_sample_draws_the_pending_scheme() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let p = Page::Appearance;
    let draw = |s: &PropSheet| {
        let mut c = Canvas::new(s.size.0 as u32, s.size.1 as u32);
        form::draw(
            &mut c,
            &text,
            &Theme::default().paint(),
            &s.pages[p.index()],
            false,
            px,
        );
        c
    };
    let s = with(&Settings {
        color_scheme: "Brick".into(),
        ..Settings::default()
    });
    let r = s.on_page(appearancepage::SAMPLE_RECT);
    let brick = reprisekit::schemes::scheme("Brick").expect("Brick is a Classic scheme");
    assert_eq!(draw(&s).get(r.x + 3, r.y + 3), brick.background.argb());
    let g = with(&Settings {
        interface: "glass".into(),
        background: "#102030".into(),
        ..Settings::default()
    });
    assert_eq!(
        draw(&g).get(r.x + 3, r.y + 3),
        Color::rgb(0x10, 0x20, 0x30).argb()
    );
}

#[test]
fn the_background_page_geometry() {
    let s = built();
    let p = Page::Background;
    assert_eq!(
        rect(&s, p, backgroundpage::MONITOR),
        Rect::new(20, 44, 191, 168)
    );
    assert_eq!(rect(&s, p, "wallpaper_label"), Rect::new(219, 44, 66, 13));
    assert_eq!(
        rect(&s, p, backgroundpage::MODE),
        Rect::new(289, 40, 89, 21)
    );
    assert_eq!(rect(&s, p, "position_label"), Rect::new(219, 230, 75, 13));
    assert_eq!(
        rect(&s, p, "wallpaper_position"),
        Rect::new(219, 246, 75, 21)
    );
    assert_eq!(rect(&s, p, "color_label"), Rect::new(303, 230, 75, 13));
    assert_eq!(rect(&s, p, "background"), Rect::new(303, 246, 75, 21));
    assert_eq!(rect(&s, p, "use_for_label"), Rect::new(219, 276, 44, 13));
    assert_eq!(
        rect(&s, p, backgroundpage::USE_FOR),
        Rect::new(267, 272, 111, 21)
    );
    assert_eq!(rect(&s, p, "icons_group"), Rect::new(20, 222, 191, 160));
    assert_eq!(rect(&s, p, "extensions_label"), Rect::new(32, 334, 167, 13));
    assert_eq!(
        rect(&s, p, backgroundpage::EXTENSIONS),
        Rect::new(32, 350, 167, 21)
    );
    for (i, id) in ["documents", "computer", "home", "desktop_icons"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            rect(&s, p, id),
            Rect::new(32, 244 + 22 * i as i32, 13, 13),
            "{id}"
        );
    }
    assert_eq!(
        rect(&s, p, backgroundpage::WALLPAPER),
        Rect::new(219, 66, 159, 123)
    );
    assert_eq!(
        rect(&s, p, backgroundpage::BROWSE),
        Rect::new(303, 196, 75, 23)
    );
    assert_eq!(rect(&s, p, "widgets_group"), Rect::new(219, 300, 159, 82));
    assert_eq!(rect(&s, p, "widget_clock"), Rect::new(231, 322, 13, 13));
    assert_eq!(rect(&s, p, "widget_meter"), Rect::new(231, 366, 13, 13));
    assert_eq!(
        rect(&s, p, backgroundpage::INTERVAL),
        Rect::new(154, 392, 120, 21)
    );
    assert_eq!(
        rect(&s, p, "slideshow_shuffle"),
        Rect::new(284, 396, 13, 13)
    );
    assert_eq!(rect(&s, p, WATER), Rect::new(20, 424, 13, 13));
    assert_eq!(rect(&s, p, WATER_STYLE), Rect::new(132, 420, 80, 21));
    assert_eq!(rect(&s, p, "water_note"), Rect::new(218, 424, 160, 13));
    inside_page(&s, p);
}

#[test]
fn unticking_an_icon_keeps_the_recycle_bin() {
    let p = Page::Background;
    let mut got = Settings::default();
    let mut s = with(&got);
    tick(&mut s, &mut got, p, "home", false);
    assert_eq!(got.system_icons, ["documents", "computer", "recycle-bin"]);
    tick(&mut s, &mut got, p, "documents", false);
    tick(&mut s, &mut got, p, "home", true);
    assert_eq!(
        got.system_icons,
        ["computer", "recycle-bin", "home"],
        "a ticked icon goes at the end"
    );
}

#[test]
fn the_position_greys_without_a_wallpaper() {
    let p = Page::Background;
    let s = built();
    assert!(!enabled_on(&s, p, "wallpaper_position") && !enabled_on(&s, p, "position_label"));
    let s = with(&Settings {
        wallpaper: "/w/a.png".into(),
        ..Settings::default()
    });
    assert!(enabled_on(&s, p, "wallpaper_position") && enabled_on(&s, p, "position_label"));
}

#[test]
fn the_extensions_combo_writes_hide_extensions_and_stays_live_without_the_files() {
    let p = Page::Background;
    let mut got = Settings::default();
    let mut s = with(&got);
    pick(&mut s, &mut got, p, backgroundpage::EXTENSIONS, 1);
    assert!(got.hide_extensions);
    pick(&mut s, &mut got, p, backgroundpage::EXTENSIONS, 0);
    assert!(!got.hide_extensions);
    tick(&mut s, &mut got, p, "desktop_icons", false);
    assert!(
        enabled_on(&s, p, backgroundpage::EXTENSIONS),
        "Explorer still reads the key"
    );
}

/// The Color button shows the desktop colour the interface and scheme give until one is picked, and follows a scheme picked meanwhile.
#[test]
fn the_colour_button_shows_the_desktop_the_look_gives() {
    let colour = |s: &PropSheet| match &s.pages[Page::Background.index()]
        .item("background")
        .unwrap()
        .control
    {
        Control::Color(b) => b.color,
        _ => panic!("background is a colour button"),
    };
    let mut got = Settings::default();
    let mut s = with(&got);
    assert_eq!(colour(&s), Theme::default().colors.background);
    let brick = rows(&s, Page::Appearance, appearancepage::CLASSIC_SCHEME)
        .0
        .iter()
        .position(|n| n == "Brick")
        .unwrap();
    pick(
        &mut s,
        &mut got,
        Page::Appearance,
        appearancepage::CLASSIC_SCHEME,
        brick,
    );
    assert_eq!(
        colour(&s),
        reprisekit::schemes::scheme("Brick").unwrap().background
    );
    let s = with(&Settings {
        background: "#336699".into(),
        ..Settings::default()
    });
    assert_eq!(colour(&s), Color::rgb(0x33, 0x66, 0x99));
}

#[test]
fn the_monitor_shows_the_colour_then_the_picture_and_keeps_it_while_the_next_is_read() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let at = Page::Background.index();
    let mut want = Settings {
        background: "#102030".into(),
        ..Settings::default()
    };
    let mut s = with(&want);
    let r = s.on_page(backgroundpage::MONITOR_RECT);
    let (sx, sy, _, _) = reprisekit::classic::assets::MONITOR_SCREEN;
    let at_screen = |s: &PropSheet, x: i32, y: i32| {
        let mut c = Canvas::new(s.size.0 as u32, s.size.1 as u32);
        form::draw(
            &mut c,
            &text,
            &Theme::default().paint(),
            &s.pages[at],
            false,
            px,
        );
        c.get(r.x + sx + x, r.y + sy + y)
    };
    let bg = 0xFF10_2030;
    backgroundpage::show(&mut s.pages[at], &want, "", None, None, true);
    assert_eq!(
        at_screen(&s, 76, 56),
        bg,
        "no picture shown yet: the colour, even with a picture on its way"
    );
    // An 8 px red picture from a 960 px wide file on a 1920 px screen is centred at half the screen's width: 76 px of the 152.
    want.wallpaper = "/w/red.png".into();
    want.wallpaper_position = "center".into();
    let mut red = Canvas::new(8, 8);
    red.fill_rect(red.bounds(), Color::rgb(255, 0, 0));
    let pic = backgroundpage::Picture {
        path: "/w/red.png".into(),
        canvas: Some(red),
        source_w: 960,
    };
    backgroundpage::show(
        &mut s.pages[at],
        &want,
        "/w/red.png",
        Some(&pic),
        None,
        false,
    );
    assert_eq!(
        at_screen(&s, 76, 56),
        0xFFFF_0000,
        "the middle of the screen"
    );
    assert_eq!(
        at_screen(&s, 2, 2),
        bg,
        "the colour round a centred picture"
    );
    want.wallpaper = "/w/blue.png".into();
    backgroundpage::show(
        &mut s.pages[at],
        &want,
        "/w/blue.png",
        Some(&pic),
        None,
        true,
    );
    assert_eq!(
        at_screen(&s, 76, 56),
        0xFFFF_0000,
        "red stays while blue is decoded"
    );
    backgroundpage::show(&mut s.pages[at], &want, "", None, None, true);
    assert_eq!(
        at_screen(&s, 76, 56),
        0xFFFF_0000,
        "red stays while a slideshow folder is listed"
    );
    backgroundpage::show(
        &mut s.pages[at],
        &want,
        "/w/blue.png",
        Some(&pic),
        None,
        false,
    );
    assert_eq!(at_screen(&s, 76, 56), bg, "blue did not decode: the colour");
}

#[test]
fn the_fonts_and_icons_page_geometry() {
    let s = built();
    let p = Page::FontsAndIcons;
    assert_eq!(rect(&s, p, "fonts_group"), Rect::new(20, 44, 358, 112));
    assert_eq!(rect(&s, p, "font_family"), Rect::new(32, 76, 264, 20));
    assert_eq!(rect(&s, p, "font_browse"), Rect::new(300, 75, 66, 23));
    assert_eq!(rect(&s, p, "font_shell_dlg"), Rect::new(116, 114, 180, 20));
    assert_eq!(rect(&s, p, "shell_dlg_browse"), Rect::new(300, 113, 66, 23));
    assert_eq!(rect(&s, p, "font_size_px"), Rect::new(32, 114, 50, 20));
    assert_eq!(
        rect(&s, p, "font_size_units"),
        Rect::new(GX + 56, 118, 20, 13)
    );
    assert_eq!(rect(&s, p, "smoothing_group"), Rect::new(20, 164, 358, 98));
    assert_eq!(
        rect(&s, p, "font_antialias"),
        Rect::new(GX + 88, 186, 13, 13)
    );
    assert_eq!(
        rect(&s, p, "font_subpixel"),
        Rect::new(GX + 88, 208, 100, 21)
    );
    assert_eq!(
        rect(&s, p, "contrast_label"),
        Rect::new(GX + 196, 212, 58, 13)
    );
    assert_eq!(
        rect(&s, p, "font_contrast"),
        Rect::new(GX + 258, 208, 72, 21)
    );
    assert_eq!(rect(&s, p, "font_smoothing").y, 234);
    assert_eq!(rect(&s, p, "icons_group"), Rect::new(20, 270, 358, 48));
    assert_eq!(rect(&s, p, "icon_theme"), Rect::new(92, 290, 274, 21));
    assert_eq!(rect(&s, p, "windows_group"), Rect::new(20, 326, 358, 46));
    assert_eq!(rect(&s, p, "frame_width"), Rect::new(112, 344, 50, 20));
    assert_eq!(rect(&s, p, "frame_units"), Rect::new(168, 348, 20, 13));
    assert_eq!(rect(&s, p, "caption_label"), Rect::new(196, 348, 88, 13));
    assert_eq!(rect(&s, p, "caption_height"), Rect::new(288, 344, 50, 20));
    assert_eq!(rect(&s, p, "caption_units"), Rect::new(344, 348, 20, 13));
    assert_eq!(rect(&s, p, "toolkits_group"), Rect::new(20, 380, 358, 88));
    assert_eq!(rect(&s, p, "gtk_theme"), Rect::new(120, 398, 246, 21));
    assert_eq!(
        rect(&s, p, "qt_platform_theme"),
        Rect::new(120, 424, 246, 21)
    );
    assert_eq!(rect(&s, p, "gtk4_colors"), Rect::new(32, 450, 13, 13));
    assert_eq!(rect(&s, p, "toolkits_note").y, 470);
    let fi = &s.pages[p.index()];
    assert!(
        fi.item("menus_group").is_none(),
        "the Menus group is on Effects"
    );
    inside_page(&s, p);
}

/// Each interface's default family shows whole in the Family box at every text size, in each
/// face the interface's layouts are drawn for, also in a window cut short.
#[test]
fn the_default_family_shows_whole_in_the_family_box() {
    let s = built();
    let cut = Area::shown(&s, (s.size.0, s.size.1 - 100));
    assert!(cut.under_min() > 0, "a window cut short narrows the column");
    let over = reprisekit::interfaces::overflows(|i, theme, text| {
        let family = Settings::for_interface(i.as_str()).font_family;
        let mut over = Vec::new();
        for (name, a) in [("smallest", Area::MIN), ("cut short", cut)] {
            let mut form = fonts_and_icons(a, &[], &[], true, SMOOTH_W);
            if let Some(Control::Edit { edit, .. }) =
                form.item_mut("font_family").map(|it| &mut it.control)
            {
                *edit = reprisekit::textedit::TextEdit::new(family.clone(), false);
            }
            let p = theme.paint();
            form.drawn_with(&p);
            let (w, h) = theme.text.size(s.size);
            let mut c = Canvas::new(w as u32, h as u32);
            form::draw(&mut c, text, &p, &form, false, theme.fonts.size_px);
            let Some(Control::Edit { first, .. }) = form.item("font_family").map(|it| &it.control)
            else {
                panic!("the Family box is an edit");
            };
            let hidden = text.measure(&family[..first.get()], false, theme.fonts.size_px);
            if hidden > 0 {
                over.push((name.to_string(), "font_family", hidden));
            }
        }
        over
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

#[test]
fn fonts_and_icons_name_the_text_size_page_and_both_smoothings() {
    let s = built();
    let p = Page::FontsAndIcons;
    let id = crate::displaypage::TEXT_SIZE_NOTE;
    assert_eq!(rect(&s, p, id), Rect::new(GX, 138, 334, 13));
    let note = s.pages[p.index()].item(id).unwrap();
    let Control::Link { label, enabled, .. } = &note.control else {
        panic!("a link, as on Display: {:?}", note.control);
    };
    assert!(enabled);
    assert_eq!(
        label,
        "Text size on the Text and Keys page enlarges all text."
    );
    assert_eq!(lines(&s, p, "reprise_text_label"), ["Reprise text:"]);
    assert_eq!(lines(&s, p, "smoothing_label"), ["&Other programs:"]);
}

#[test]
fn the_effects_page_geometry() {
    let s = built();
    let p = Page::Effects;
    assert_eq!(p.label(), "Effects");
    assert_eq!(rect(&s, p, "effects_group"), Rect::new(20, 44, 358, 356));
    assert_eq!(rect(&s, p, "reduce_motion"), Rect::new(GX, 66, 13, 13));
    assert_eq!(rect(&s, p, "window_animation"), Rect::new(GX, 88, 13, 13));
    assert_eq!(rect(&s, p, "open_label"), Rect::new(50, 114, 40, 13));
    assert_eq!(rect(&s, p, "window_open_ms"), Rect::new(94, 110, 50, 20));
    assert_eq!(rect(&s, p, "close_label"), Rect::new(190, 114, 40, 13));
    assert_eq!(rect(&s, p, "window_close_ms"), Rect::new(234, 110, 50, 20));
    assert_eq!(rect(&s, p, "close_units"), Rect::new(288, 114, 20, 13));
    assert_eq!(rect(&s, p, "hover_fade"), Rect::new(GX, 144, 13, 13));
    assert_eq!(rect(&s, p, "in_label"), Rect::new(50, 170, 40, 13));
    assert_eq!(rect(&s, p, "hover_in_ms"), Rect::new(94, 166, 50, 20));
    assert_eq!(rect(&s, p, "in_units"), Rect::new(148, 170, 20, 13));
    assert_eq!(rect(&s, p, "out_label"), Rect::new(190, 170, 40, 13));
    assert_eq!(rect(&s, p, "hover_out_ms"), Rect::new(234, 166, 50, 20));
    assert_eq!(rect(&s, p, "out_units"), Rect::new(288, 170, 20, 13));
    assert_eq!(rect(&s, p, "session_fade"), Rect::new(GX, 200, 13, 13));
    assert_eq!(rect(&s, p, "logon_animation"), Rect::new(GX, 222, 13, 13));
    assert_eq!(rect(&s, p, "peek_fade"), Rect::new(GX, 244, 13, 13));
    assert_eq!(rect(&s, p, "tooltip_fade"), Rect::new(GX, 266, 13, 13));
    assert_eq!(rect(&s, p, "preview_fade"), Rect::new(GX, 288, 13, 13));
    assert_eq!(rect(&s, p, "switcher_fade"), Rect::new(GX, 310, 13, 13));
    assert_eq!(
        rect(&s, p, "minimize_animation"),
        Rect::new(GX, 332, 13, 13)
    );
    assert_eq!(rect(&s, p, "task_button_slide"), Rect::new(GX, 354, 13, 13));
    assert_eq!(rect(&s, p, "switcher_glide"), Rect::new(GX, 376, 13, 13));
    assert_eq!(rect(&s, p, "menus_group"), Rect::new(20, 410, 358, 74));
    assert_eq!(rect(&s, p, "menu_shadow"), Rect::new(96, 428, 50, 20));
    assert_eq!(rect(&s, p, "menu_hover_ms"), Rect::new(246, 428, 50, 20));
    assert_eq!(rect(&s, p, "menu_hover_units"), Rect::new(300, 432, 20, 13));
    assert_eq!(rect(&s, p, "menu_fade_ms"), Rect::new(96, 454, 50, 20));
    assert_eq!(rect(&s, p, "menu_animation"), Rect::new(246, 454, 110, 21));
    inside_page(&s, p);
}

#[test]
fn effects_put_units_after_their_fields() {
    let s = built();
    let p = Page::Effects;
    assert_eq!(lines(&s, p, "open_label"), ["&Open:"]);
    assert_eq!(rect(&s, p, "open_units"), Rect::new(GX + 116, 114, 20, 13));
    assert_eq!(
        rect(&s, p, "shadow_units"),
        Rect::new(GX + 118, 432, 20, 13)
    );
    assert_eq!(lines(&s, p, "shadow_units"), ["px"]);
    assert_eq!(
        rect(&s, p, "menu_fade_units"),
        Rect::new(GX + 118, 458, 20, 13)
    );
    inside_page(&s, p);
}

#[test]
fn the_menu_timings_go_in_and_come_back_out_on_effects() {
    let want = Settings {
        menu_shadow: 4,
        menu_hover_ms: 250,
        menu_fade_ms: 0,
        menu_animation: "slide".into(),
        ..Settings::default()
    };
    let s = with(&want);
    let fx = &s.pages[Page::Effects.index()];
    let value = |id: &str| match &fx
        .item(id)
        .unwrap_or_else(|| panic!("{id} is on Effects"))
        .control
    {
        Control::UpDown(u) => u.value(),
        _ => panic!("{id} is an up-down"),
    };
    assert_eq!(
        (
            value("menu_shadow"),
            value("menu_hover_ms"),
            value("menu_fade_ms")
        ),
        (4, 250, 0)
    );
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(got, want);
}

fn set_check(s: &mut PropSheet, got: &mut Settings, id: &str, on: bool) {
    if let Some(Control::Check { checked, .. }) = s.pages[Page::Effects.index()]
        .item_mut(id)
        .map(|i| &mut i.control)
    {
        *checked = on;
    }
    read_one(s, id, got);
    follow(s, got);
}

#[test]
fn the_effect_spins_grey_with_their_check() {
    let mut got = Settings::for_interface("glass");
    let mut s = with(&got);
    let p = Page::Effects;
    assert!(enabled_on(&s, p, "window_open_ms") && enabled_on(&s, p, "hover_out_ms"));
    set_check(&mut s, &mut got, "window_animation", false);
    assert!(!enabled_on(&s, p, "window_open_ms") && !enabled_on(&s, p, "window_close_ms"));
    assert!(
        enabled_on(&s, p, "hover_in_ms"),
        "the other group keeps going"
    );
    set_check(&mut s, &mut got, "hover_fade", false);
    assert!(!enabled_on(&s, p, "hover_in_ms") && !enabled_on(&s, p, "hover_out_ms"));
}

#[test]
fn reduce_motion_greys_every_motion_and_shows_on_magnifier_and_filters_too() {
    let mut got = Settings::for_interface("glass");
    let mut s = with(&got);
    let p = Page::Effects;
    let motion = [
        "window_animation",
        "window_open_ms",
        "hover_fade",
        "hover_in_ms",
        "session_fade",
        "logon_animation",
        "peek_fade",
        "tooltip_fade",
        "preview_fade",
        "switcher_fade",
        "minimize_animation",
        "task_button_slide",
        "switcher_glide",
        "menu_fade_ms",
        "menu_animation",
    ];
    assert!(motion.iter().all(|id| enabled_on(&s, p, id)));
    set_check(&mut s, &mut got, "reduce_motion", true);
    assert!(got.reduce_motion);
    for id in motion {
        assert!(!enabled_on(&s, p, id), "{id} greys");
    }
    assert!(enabled_on(&s, p, "menu_shadow"), "the shadow is no motion");
    let vision = Page::MagnifierFilters;
    assert_eq!(
        s.pages[vision.index()].checked(crate::magnifierpage::REDUCE_MOTION),
        Some(true),
        "the same switch on Magnifier and Filters"
    );
    set_check(&mut s, &mut got, "reduce_motion", false);
    assert!(motion.iter().all(|id| enabled_on(&s, p, id)));
    assert_eq!(
        s.pages[vision.index()].checked(crate::magnifierpage::REDUCE_MOTION),
        Some(false)
    );
}

#[test]
fn reduce_motion_greys_the_task_slide_and_desktop_switch_with_a_note() {
    let mut got = Settings {
        desktops: 4,
        desktop_animation: "slide".into(),
        ..Settings::for_interface("glass")
    };
    let mut s = with(&got);
    let held = [
        (Page::Taskbar, "taskbar_slide"),
        (Page::VirtualDesktops, "animation_label"),
        (Page::VirtualDesktops, "desktop_animation"),
        (Page::VirtualDesktops, "duration_label"),
        (Page::VirtualDesktops, "desktop_animation_ms"),
        (Page::VirtualDesktops, "duration_units"),
    ];
    let notes = [
        (Page::Taskbar, "taskbar_slide_note"),
        (Page::VirtualDesktops, "desktop_animation_note"),
    ];
    assert!(held.iter().all(|&(p, id)| enabled_on(&s, p, id)));
    for (p, id) in notes {
        assert_eq!(lines(&s, p, id), [""], "{id} is blank");
    }
    set_check(&mut s, &mut got, "reduce_motion", true);
    for (p, id) in held {
        assert!(!enabled_on(&s, p, id), "{id} greys");
    }
    assert_eq!(
        lines(&s, Page::Taskbar, "taskbar_slide_note"),
        ["(Reduce motion)"]
    );
    assert_eq!(
        lines(&s, Page::VirtualDesktops, "desktop_animation_note"),
        ["Off while Reduce motion is on (Effects page)"]
    );
    assert!(
        enabled_on(&s, Page::VirtualDesktops, "desktops"),
        "the desktop count is no motion"
    );
    set_check(&mut s, &mut got, "reduce_motion", false);
    assert!(held.iter().all(|&(p, id)| enabled_on(&s, p, id)));
    for (p, id) in notes {
        assert_eq!(lines(&s, p, id), [""], "{id} is blank again");
    }
}

#[test]
fn the_night_light_page_geometry() {
    let s = built();
    let p = Page::NightLight;
    assert_eq!(rect(&s, p, "nl_enabled"), Rect::new(20, 44, 13, 13));
    assert_eq!(rect(&s, p, "nl_color_group"), Rect::new(20, 70, 358, 76));
    assert_eq!(rect(&s, p, "nl_temp_value"), Rect::new(286, 90, 80, 13));
    assert_eq!(
        rect(&s, p, "nl_temperature"),
        Rect::new(78, 111, 238, trackbar::HEIGHT)
    );
    assert_eq!(rect(&s, p, "nl_cool"), Rect::new(322, 117, 44, 13));
    assert_eq!(
        rect(&s, p, "nl_schedule_group"),
        Rect::new(20, 156, 358, 104)
    );
    assert_eq!(rect(&s, p, "nl_sun"), Rect::new(32, 178, 12, 12));
    assert_eq!(rect(&s, p, "nl_fixed"), Rect::new(32, 200, 12, 12));
    assert_eq!(rect(&s, p, "nl_from"), Rect::new(90, 226, 70, 20));
    assert_eq!(rect(&s, p, "nl_to"), Rect::new(210, 226, 70, 20));
    inside_page(&s, p);
}

#[test]
fn night_light_values_go_in_and_come_back_out() {
    let want = Settings {
        nl_enabled: true,
        nl_temperature: 3400,
        nl_schedule: "fixed".into(),
        nl_from: "20:30".into(),
        nl_to: "06:05".into(),
        ..Settings::default()
    };
    let s = with(&want);
    let page = &s.pages[Page::NightLight.index()];
    assert_eq!(page.track_pos("nl_temperature"), Some(9));
    assert_eq!(page.checked("nl_fixed"), Some(true));
    assert_eq!(page.checked("nl_sun"), Some(false));
    match &page.item("nl_from").unwrap().control {
        Control::Time(tf) => assert_eq!(tf.text().0, "20:30"),
        _ => panic!("nl_from is a time field"),
    }
    match &page.item("nl_temp_value").unwrap().control {
        Control::Label { text, .. } => assert_eq!(text, "3400 K"),
        _ => panic!("a label"),
    }
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(got, want);
}

#[test]
fn the_night_light_controls_follow_the_check_box_and_the_schedule() {
    let enabled = |s: &PropSheet, id: &str| match &s.pages[Page::NightLight.index()]
        .item(id)
        .unwrap()
        .control
    {
        Control::Label { enabled, .. } | Control::Radio { enabled, .. } => *enabled,
        Control::TrackBar(t) => t.enabled,
        Control::Time(t) => t.enabled,
        _ => panic!("{id} has no greyed state here"),
    };
    let off = with(&Settings::default());
    for id in ["nl_temperature", "nl_warm", "nl_sun", "nl_from"] {
        assert!(!enabled(&off, id), "{id} greys while off");
    }
    let sun = Settings {
        nl_enabled: true,
        ..Settings::default()
    };
    let s = with(&sun);
    assert!(enabled(&s, "nl_temperature"));
    assert!(enabled(&s, "nl_fixed"));
    assert!(!enabled(&s, "nl_from"), "sunset needs no times");
    assert!(!enabled(&s, "nl_to_label"));
    let fixed = Settings {
        nl_schedule: "fixed".into(),
        ..sun
    };
    let s = with(&fixed);
    assert!(enabled(&s, "nl_from"));
    assert!(enabled(&s, "nl_to_label"));
}

#[test]
fn automatic_toolkits_are_the_first_rows() {
    let sheet = with(&Settings::default());
    let page = &sheet.pages[Page::FontsAndIcons.index()];
    assert_eq!(page.combo_selected("gtk_theme"), Some(0));
    assert_eq!(page.combo_selected("qt_platform_theme"), Some(0));
    let mut got = Settings {
        gtk_theme: "stale".into(),
        qt_platform_theme: "stale".into(),
        ..Settings::default()
    };
    read_all(&sheet, &mut got);
    assert_eq!(
        (got.gtk_theme.as_str(), got.qt_platform_theme.as_str()),
        ("auto", "auto")
    );
    let odd = Settings {
        gtk_theme: "Gone".into(),
        qt_platform_theme: "lxqt".into(),
        ..Settings::default()
    };
    let mut got = Settings::default();
    read_all(&with(&odd), &mut got);
    assert_eq!(
        (got.gtk_theme.as_str(), got.qt_platform_theme.as_str()),
        ("Gone", "lxqt")
    );
}

/// "Reprise (follows the look)" is each toolkit combo's second row and reads
/// back as "reprise"; the Qt one is greyed without qt6ct or qt5ct.
#[test]
fn reprise_toolkits_are_the_second_rows_and_qt_needs_a_tool() {
    let want = Settings {
        gtk_theme: TOOLKIT_REPRISE.into(),
        qt_platform_theme: TOOLKIT_REPRISE.into(),
        ..Settings::default()
    };
    let sheet = with(&want);
    let page = &sheet.pages[Page::FontsAndIcons.index()];
    assert_eq!(page.combo_selected("gtk_theme"), Some(1));
    assert_eq!(page.combo_selected("qt_platform_theme"), Some(1));
    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!(
        (got.gtk_theme.as_str(), got.qt_platform_theme.as_str()),
        ("reprise", "reprise")
    );
    let qt_row = |tools| {
        let page = fonts_and_icons(Area::MIN, &[], &[], tools, SMOOTH_W);
        match &page.item("qt_platform_theme").unwrap().control {
            Control::Combo(c) => (c.items[1].text.clone(), c.items[1].greyed),
            _ => unreachable!("the Qt style is a combo"),
        }
    };
    assert_eq!(qt_row(true), (reprise_toolkit_row(), false));
    assert_eq!(qt_row(false), (reprise_toolkit_row(), true));
}

/// A column wide enough sets the Subpixels and Contrast choices beside the check box, and the
/// groups below stand where they stood without them. A narrower column, or a check box label wider
/// than its room, puts them on a row of their own.
#[test]
fn a_wide_fonts_and_icons_page_puts_subpixels_and_contrast_beside_smoothing_while_they_fit() {
    let placed = |f: &Form, id| {
        (f.item(id).unwrap()).placed(&reprisekit::controls::metrics::ControlMetrics::CLASSIC)
    };
    let form = |w, smooth_w| {
        let a = Area::of_size((CLIENT.0 + w, CLIENT.1), 0);
        appearance::fonts_and_icons(a, &[], &[], true, smooth_w)
    };
    let wide = form(200, SMOOTH_W);
    let at = |id| placed(&wide, id);
    assert_eq!(at("smoothing_group").height, 72);
    assert_eq!(at("subpixel_label"), Rect::new(GX + 224, 186, 60, 13));
    assert_eq!(at("font_subpixel"), Rect::new(GX + 288, 182, 100, 21));
    assert_eq!(at("contrast_label"), Rect::new(GX + 396, 186, 58, 13));
    assert_eq!(at("font_contrast"), Rect::new(GX + 458, 182, 72, 21));
    assert_eq!(at("font_smoothing").y, 208);
    assert_eq!(at("icons_group").y, 244);
    assert_eq!(at("toolkits_note").y, 444);
    let narrow = appearance::fonts_and_icons(Area::MIN, &[], &[], true, SMOOTH_W);
    for (name, f) in [
        ("a column too narrow", form(100, SMOOTH_W)),
        ("a long label", form(200, SMOOTH_W + 1)),
    ] {
        for id in [
            "subpixel_label",
            "font_subpixel",
            "contrast_label",
            "font_contrast",
        ] {
            assert_eq!(
                placed(&f, id),
                placed(&narrow, id),
                "{name}: {id} sits on its own row"
            );
        }
        assert_eq!(placed(&f, "font_smoothing").y, 234, "{name}");
        assert_eq!(placed(&f, "smoothing_group").height, 98, "{name}");
    }
}

#[test]
fn smooth_the_edges_fits_beside_subpixels_in_every_look() {
    use reprisekit::interface::Interface;
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i);
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        let w = appearance::smooth_w(&text, &theme);
        assert!(
            w <= SMOOTH_W,
            "{i:?}: Smooth the edges is {w} px, its room {SMOOTH_W}"
        );
    }
}

#[test]
fn subpixels_start_off_read_back_their_pick_and_grey_with_smoothing() {
    let enabled = |s: &PropSheet, id: &str| match &s.pages[Page::FontsAndIcons.index()]
        .item(id)
        .unwrap()
        .control
    {
        Control::Label { enabled, .. } => *enabled,
        Control::Combo(c) => c.enabled,
        _ => panic!("{id} has no greyed state here"),
    };
    let sheet = with(&Settings::default());
    let page = &sheet.pages[Page::FontsAndIcons.index()];
    assert_eq!(page.combo_selected("font_subpixel"), Some(0));
    let rgb = Settings {
        font_antialias: true,
        font_subpixel: "rgb".into(),
        ..Settings::default()
    };
    let sheet = with(&rgb);
    let page = &sheet.pages[Page::FontsAndIcons.index()];
    assert_eq!(page.combo_selected("font_subpixel"), Some(2));
    assert!(enabled(&sheet, "font_subpixel"));
    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!(got.font_subpixel, "rgb");
    let sheet = with(&Settings {
        font_antialias: false,
        ..rgb
    });
    for id in ["subpixel_label", "font_subpixel"] {
        assert!(!enabled(&sheet, id), "{id} greys");
    }
}

#[test]
fn text_contrast_starts_off_reads_back_its_pick_and_greys_with_smoothing() {
    let enabled = |s: &PropSheet, id: &str| match &s.pages[Page::FontsAndIcons.index()]
        .item(id)
        .unwrap()
        .control
    {
        Control::Label { enabled, .. } => *enabled,
        Control::Combo(c) => c.enabled,
        _ => panic!("{id} has no greyed state here"),
    };
    let sheet = with(&Settings::default());
    let page = &sheet.pages[Page::FontsAndIcons.index()];
    assert_eq!(page.combo_selected("font_contrast"), Some(0));
    let strong = Settings {
        font_antialias: true,
        font_contrast: "strong".into(),
        ..Settings::default()
    };
    let sheet = with(&strong);
    let page = &sheet.pages[Page::FontsAndIcons.index()];
    assert_eq!(page.combo_selected("font_contrast"), Some(2));
    assert!(enabled(&sheet, "font_contrast"));
    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!(got.font_contrast, "strong");
    let sheet = with(&Settings {
        font_antialias: false,
        ..strong
    });
    for id in ["contrast_label", "font_contrast"] {
        assert!(!enabled(&sheet, id), "{id} greys");
    }
}

#[test]
fn font_smoothing_starts_on_grayscale_and_reads_back_its_pick() {
    let sheet = with(&Settings::default());
    let page = &sheet.pages[Page::FontsAndIcons.index()];
    assert_eq!(page.combo_selected("font_smoothing"), Some(0));
    let none = Settings {
        font_smoothing: "none".into(),
        ..Settings::default()
    };
    let sheet = with(&none);
    assert_eq!(
        sheet.pages[Page::FontsAndIcons.index()].combo_selected("font_smoothing"),
        Some(2)
    );
    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!(got.font_smoothing, "none");
}

#[test]
fn the_icon_theme_list_shows_names_and_saves_folder_ids() {
    let want = Settings {
        icon_theme: "hicolor".into(),
        ..Settings::default()
    };
    let mut sheet = with(&want);
    let page = &mut sheet.pages[Page::FontsAndIcons.index()];
    let Some(Control::Combo(c)) = page.item("icon_theme").map(|i| &i.control) else {
        panic!("the theme combo")
    };
    let rows: Vec<&str> = c.items.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(rows, ["Adwaita", "Hicolor"]);
    assert_eq!(c.selected, 1, "the saved id picks its row");
    page.set_combo("icon_theme", 0);
    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!(got.icon_theme, "Adwaita");
}

#[test]
fn an_unlisted_icon_theme_still_shows() {
    let want = Settings {
        icon_theme: "gone".into(),
        ..Settings::default()
    };
    let mut sheet = with(&want);
    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!(got.icon_theme, "gone");
    let page = &mut sheet.pages[Page::FontsAndIcons.index()];
    let item = page.item_mut("icon_theme").expect("the theme combo");
    let field = item.rect;
    let Control::Combo(c) = &mut item.control else {
        panic!("the theme combo")
    };
    assert_eq!(c.items.len(), 3, "both themes and the unlisted one");
    c.toggle();
    let cm = reprisekit::controls::metrics::ControlMetrics::CLASSIC;
    let lay = reprisekit::controls::combo::layout(c, field, &cm);
    assert_eq!(
        (lay.list.height, lay.scrollbar),
        (3 * lay.row_h + 2, None),
        "the dropped list shows all three rows and no scrollbar"
    );
}

#[test]
fn water_styles_list_the_fluids() {
    let keys: Vec<_> = WATER_STYLES.iter().map(|c| c.0).collect();
    assert_eq!(
        keys,
        ["calm", "lively", "rain", "ink", "glow", "sparks", "neon"]
    );
    let labels: Vec<_> = WATER_STYLES.iter().skip(3).map(|c| (c.1)()).collect();
    assert_eq!(labels, ["Ink", "Glow", "Sparks", "Neon"]);
    for (key, _) in WATER_STYLES {
        assert!(reprisekit::water::Water::parse(key).is_some(), "{key}");
    }
}

#[test]
fn water_note_sits_right_of_the_style_combo_and_greys_when_off() {
    let mut s = built();
    let p = Page::Background;
    let combo = rect(&s, p, WATER_STYLE);
    let note = rect(&s, p, "water_note");
    assert!(note.x > combo.right(), "{note:?} right of {combo:?}");
    assert_eq!(lines(&s, p, "water_note"), ["Drag on the desktop to stir."]);
    let mut want = Settings {
        wallpaper_water: "off".into(),
        ..Settings::default()
    };
    follow(&mut s, &want);
    assert!(!enabled_on(&s, p, "water_note"));
    want.wallpaper_water = "calm".into();
    follow(&mut s, &want);
    assert!(enabled_on(&s, p, WATER_STYLE));
    assert!(
        !enabled_on(&s, p, "water_note"),
        "dragging draws a selection box under Calm"
    );
    want.wallpaper_water = "ink".into();
    follow(&mut s, &want);
    assert!(enabled_on(&s, p, "water_note"));
}

#[test]
fn the_water_style_greys_while_water_is_off() {
    let mut s = built();
    let mut want = Settings {
        wallpaper_water: "off".into(),
        ..Settings::default()
    };
    follow(&mut s, &want);
    assert!(
        !enabled_on(&s, Page::Background, WATER_STYLE),
        "greyed while off"
    );
    want.wallpaper_water = "rain".into();
    follow(&mut s, &want);
    assert!(enabled_on(&s, Page::Background, WATER_STYLE));
    write_forms(&mut s, &want);
    let page = &s.pages[Page::Background.index()];
    assert_eq!(
        page.combo_selected(WATER_STYLE),
        Some(2),
        "Rain is the third row"
    );
    assert!(matches!(
        page.item(WATER).map(|i| &i.control),
        Some(Control::Check { checked: true, .. })
    ));
    let mut got = Settings::default();
    tick(&mut s, &mut got, Page::Background, WATER, false);
    assert_eq!(got.wallpaper_water, "off");
    tick(&mut s, &mut got, Page::Background, WATER, true);
    assert_eq!(got.wallpaper_water, "rain");
}

#[test]
fn the_widget_boxes_tick_what_stands_and_write_desktop_widgets() {
    let p = Page::Background;
    let mut got = Settings {
        desktop_widgets: vec!["meter".into(), "clock".into()],
        ..Settings::default()
    };
    let mut s = with(&got);
    let page = &s.pages[p.index()];
    assert_eq!(page.checked("widget_clock"), Some(true));
    assert_eq!(page.checked("widget_calendar"), Some(false));
    assert_eq!(page.checked("widget_meter"), Some(true));
    tick(&mut s, &mut got, p, "widget_calendar", true);
    tick(&mut s, &mut got, p, "widget_meter", false);
    assert_eq!(got.desktop_widgets, ["clock", "calendar"]);
}

fn two_monitors(model: &str) -> Vec<backgroundpage::Monitor> {
    ["Virtual-1", "Virtual-2"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| backgroundpage::Monitor {
            name: name.into(),
            label: match model {
                "" => format!("{}. {name}", i + 1),
                m => format!("{}. {m} ({name})", i + 1),
            },
            keep: match model {
                "" => name.len(),
                _ => name.len() + " ()".len(),
            },
            ..Default::default()
        })
        .collect()
}

/// The Use for row with two monitors: all of them picked, the second picked, everywhere with
/// four desktops too, and the second of two with a long make and model, cut before its
/// connector.
#[test]
fn the_use_for_row_with_monitors_pins_its_pixels_at_scale_1_and_2() {
    use crate::backgroundpage::{USE_FOR, follow, follow_use_for, page};
    let form_for = |monitors: &[backgroundpage::Monitor], desktops: i64, pick: usize| {
        let mut f = page(crate::pages::Area::MIN);
        let s = Settings {
            desktops,
            ..Settings::default()
        };
        follow(&mut f, &s);
        follow_use_for(&mut f, &s, monitors);
        f.set_combo(USE_FOR, pick);
        f
    };
    let (plain, long) = (two_monitors(""), two_monitors("Red Hat, Inc. QEMU Monitor"));
    let form = |desktops: i64, pick: usize| form_for(&plain, desktops, pick);
    let cut = form_for(&long, 1, 2);
    match cut.item(USE_FOR).map(|i| &i.control) {
        Some(Control::Combo(c)) => assert_eq!(
            c.items.iter().map(|i| i.keep).collect::<Vec<_>>(),
            [0, " (Virtual-1)".len(), " (Virtual-2)".len()],
            "a monitor row keeps its connector"
        ),
        _ => panic!("Use for is a combo"),
    }
    let row = Rect::new(219, 270, 159, 25);
    let states = [form(1, 0), form(1, 2), form(4, 0), cut];
    let rows: Vec<[u64; 3]> = (states.iter())
        .flat_map(|f| [row_pins_at(f, row, 1), row_pins_at(f, row, 2)])
        .collect();
    assert!(
        rows[0] != rows[2] && rows[0] != rows[4],
        "the second monitor and everywhere differ from all monitors"
    );
    check_rows(
        "use_for_monitors_row",
        &[
            "all monitors x1",
            "all monitors x2",
            "monitor 2 x1",
            "monitor 2 x2",
            "everywhere x1",
            "everywhere x2",
            "long monitor 2 x1",
            "long monitor 2 x2",
        ],
        &rows,
    );
}

#[test]
fn picking_a_glass_swatch_sets_its_intensity_and_custom_keeps_it() {
    let p = Page::Appearance;
    let mut got = Settings {
        interface: "glass".into(),
        glass_custom: "#336699".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    let row = 3;
    let w = &reprisekit::glass::SWATCHES[row];
    pick(&mut s, &mut got, p, appearancepage::GLASS_COLOR, row);
    assert_eq!(got.glass_color, w.name);
    assert_eq!(got.glass_intensity, i64::from(w.intensity));
    let shown = |s: &PropSheet| match &s.pages[p.index()].item("glass_intensity").unwrap().control {
        Control::TrackBar(t) => t.pos,
        _ => panic!("a trackbar"),
    };
    assert_eq!(shown(&s), usize::from(w.intensity), "the slider moved");

    got.glass_intensity = 11;
    pick(
        &mut s,
        &mut got,
        p,
        appearancepage::GLASS_COLOR,
        reprisekit::glass::SWATCHES.len(),
    );
    assert_eq!(got.glass_color, "#336699");
    assert_eq!(got.glass_intensity, 11, "Custom keeps the slider");
    assert_eq!(shown(&s), 11);
}

#[test]
fn the_opaque_when_maximized_row_follows_the_style_default_and_writes_the_key() {
    let p = Page::Appearance;
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    tick(&mut s, &mut got, p, "glass_opaque_max", true);
    assert!(got.glass_opaque_max);
    let base = "[appearance]\ninterface = \"glass\"\n";
    let text = crate::model::save(base, &got, &crate::model::load(base)).unwrap();
    assert!(text.contains("opaque_when_maximized = true"), "{text}");
    assert!(
        crate::model::load(&text).glass_opaque_max,
        "it reads back on"
    );

    let onyx =
        crate::model::load("[appearance]\ninterface = \"glass\"\n[glass]\nstyle = \"onyx\"\n");
    assert!(onyx.glass_opaque_max, "Onyx starts opaque when maximized");
}

#[test]
fn blue_says_the_high_contrast_schemes_come_with_classic_and_glass() {
    let id = crate::appearancepage::HIGH_CONTRAST_NOTE;
    let s = under("blue");
    assert_eq!(
        lines(&s, Page::Appearance, id),
        ["High contrast schemes come with Classic and Glass."]
    );
    inside_page(&s, Page::Appearance);
    for interface in ["classic", "glass"] {
        let s = under(interface);
        assert!(
            s.pages[Page::Appearance.index()].item(id).is_none(),
            "{interface}"
        );
    }
}

#[test]
fn glass_picks_a_high_contrast_scheme_and_greys_the_glass_rows() {
    let p = Page::Appearance;
    let id = appearancepage::CONTRAST;
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    let mut s = with(&got);
    inside_page(&s, p);
    assert_eq!(
        rows(&s, p, id),
        (
            [
                "None",
                "High Contrast #1",
                "High Contrast #2",
                "High Contrast Black",
                "High Contrast White"
            ]
            .map(String::from)
            .to_vec(),
            0
        )
    );
    let glassy = ["glass_intensity", "glass_material", "glass_transparency"];
    pick(&mut s, &mut got, p, id, 3);
    assert_eq!(got.color_scheme, "High Contrast Black");
    assert_eq!(
        appearancepage::glass(&got).contrast,
        Some(reprisekit::glass::contrast::Contrast::Black),
        "the sample draws in it"
    );
    for row in glassy {
        assert!(!enabled_on(&s, p, row), "{row} greys");
    }
    for row in ["glass_blur", "glass_streaks", "glass_opaque_max"] {
        assert!(
            !enabled_on(&s, p, row),
            "{row} greys with the backdrop rows"
        );
    }
    pick(&mut s, &mut got, p, id, 0);
    assert_eq!(got.color_scheme, "");
    for row in glassy {
        assert!(enabled_on(&s, p, row), "{row} is back");
    }
    let brick = Settings {
        color_scheme: "Brick".into(),
        ..got.clone()
    };
    assert_eq!(
        rows(&with(&brick), p, id).1,
        0,
        "a Classic scheme shows as None"
    );
    assert_eq!(appearancepage::glass(&brick).contrast, None);
}

/// The Appearance page's Tab stops from Interface down, short of the sheet's buttons.
fn appearance_tab_order(s: &mut PropSheet) -> Vec<&'static str> {
    let form = &mut s.pages[Page::Appearance.index()];
    form.focus_id("interface");
    let mut order = vec!["interface"];
    while form.tab_no_wrap(false) {
        order.push(form.items[form.focus().unwrap()].id);
    }
    order.retain(|id| {
        ![
            propsheet::OK,
            propsheet::CANCEL,
            propsheet::APPLY,
            propsheet::RESTORE,
        ]
        .contains(id)
    });
    order
}

#[test]
fn appearance_tabs_in_reading_order_in_every_interface() {
    for interface in ["classic", "blue", "glass"] {
        let mut s = with(&Settings {
            interface: interface.into(),
            mode: "hours".into(),
            glass_transparency: true,
            ..Settings::default()
        });
        let order = appearance_tab_order(&mut s);
        let at: Vec<(i32, i32)> = (order.iter())
            .map(|id| rect(&s, Page::Appearance, id))
            .map(|r| (r.y, r.x))
            .collect();
        assert!(
            at.is_sorted(),
            "{interface}: Tab goes top to bottom, left to right in a row: {order:?} at {at:?}"
        );
    }
}

#[test]
fn glass_tabs_row_by_row_to_the_high_contrast_palette_last_and_alt_p_reaches_it() {
    let mut s = with(&Settings {
        interface: "glass".into(),
        mode: "hours".into(),
        glass_transparency: true,
        ..Settings::default()
    });
    assert_eq!(
        appearance_tab_order(&mut s),
        [
            "interface",
            "mode",
            appearancepage::GLASS_COLOR,
            "glass_style",
            "glass_intensity",
            "glass_material",
            "glass_frame",
            "glass_blur",
            "glass_transparency",
            "glass_streaks",
            "glass_fast_drag",
            "dark_from",
            "dark_to",
            "glass_blur_frames",
            "glass_opaque_max",
            appearancepage::CONTRAST,
        ]
    );
    let form = &mut s.pages[Page::Appearance.index()];
    form.focus_id("interface");
    form.key(form::Key::Access('p'));
    assert_eq!(
        form.focus().map(|f| form.items[f].id),
        Some(appearancepage::CONTRAST),
        "Alt+P focuses the palette"
    );
}
