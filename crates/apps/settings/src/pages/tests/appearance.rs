use super::*;
use reprisekit::controls::form;

#[test]
fn the_classic_dark_scheme_lists_the_dark_schemes_and_greys_under_light() {
    let p = Page::Appearance;
    let mut got = Settings::default();
    let mut s = with(&got);
    let (names, at) = rows(&s, p, appearancepage::DARK_SCHEME);
    assert_eq!(names[at], "One Dark", "the default shows picked");
    assert!(names.iter().all(|n| { reprisekit::schemes::scheme(n).is_some_and(|c| c.is_dark()) }));
    assert!(names.contains(&"Nord".to_string()) && !names.contains(&"Brick".to_string()));
    assert!(!enabled_on(&s, p, appearancepage::DARK_SCHEME), "greyed under Light");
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
    assert!(!enabled_on(&s, p, appearancepage::DARK_SCHEME), "the dark scheme is greyed");
}

#[test]
fn the_mode_combo_offers_the_schedules_and_the_hours_grey_unless_picked() {
    let p = Page::Appearance;
    let mut got = Settings { interface: "glass".into(), ..Settings::default() };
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
    assert_eq!(rect(&s, p, "dark_hours_label"), Rect::new(232, 410, 146, 13));
    assert_eq!(rect(&s, p, "dark_from"), Rect::new(232, 426, 62, 20));
    assert_eq!(rect(&s, p, "dark_to"), Rect::new(316, 426, 62, 20));
    inside_page(&s, p);
    if let Some(Control::Time(tf)) =
        s.pages[p.index()].item_mut("dark_from").map(|i| &mut i.control)
    {
        tf.set(21, 30, 0);
    }
    read_one(&s, "dark_from", &mut got);
    assert_eq!((got.dark_from.as_str(), got.dark_to.as_str()), ("21:30", "07:00"));
}

#[test]
fn the_dark_hours_row_pins_its_pixels_in_every_look() {
    let s = Settings { interface: "glass".into(), mode: "hours".into(), ..Settings::default() };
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
fn the_preview_radios_start_on_the_modes_face_and_write_no_key() {
    let p = Page::Appearance;
    for (mode, dark) in [("light", false), ("dark", true)] {
        let mut got = Settings { mode: mode.into(), ..Settings::default() };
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
    let s = Settings { interface: "glass".into(), glass_intensity: 30, ..Settings::default() };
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
fn the_sample_takes_glass_material_frame_and_style() {
    use reprisekit::glass::{Frame, Material, Style};
    let p = Page::Appearance;
    let mut got = Settings { interface: "glass".into(), ..Settings::default() };
    let mut s = with(&got);
    assert_eq!(
        rows(&s, p, "glass_material"),
        (vec!["Frosted".into(), "Smoked".into(), "Molten".into()], 0)
    );
    assert_eq!(rows(&s, p, "glass_frame"), (vec!["Rounded".into(), "Square".into()], 0));
    assert_eq!(rows(&s, p, "glass_style"), (vec!["Glass".into(), "Glass: Onyx".into()], 0));
    for id in ["glass_material", "glass_frame", "glass_style"] {
        pick(&mut s, &mut got, p, id, 1);
    }
    let g = appearancepage::glass(&got);
    assert_eq!(
        (g.material, g.frame, g.style),
        (Material::Smoked, Frame::Square, Style::Onyx),
        "the sample draws with them"
    );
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
    let blue = under("blue");
    assert!(blue.pages[p.index()].item(appearancepage::DARK_SCHEME).is_none(), "Classic's own");
    let mut got = Settings { interface: "glass".into(), ..Settings::default() };
    let mut s = with(&got);
    assert!(glass_rows.iter().all(|id| s.pages[p.index()].item(id).is_some()));
    s.pages[p.index()].focus_id("interface");
    pick(&mut s, &mut got, p, "interface", 1);
    assert_eq!(got.interface, "blue");
    assert!(s.pages[p.index()].item(appearancepage::GLASS_COLOR).is_none());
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
    assert!(glass_rows.iter().all(|id| s.pages[p.index()].item(id).is_none()));
    let focused = |s: &PropSheet| {
        let form = &s.pages[p.index()];
        form.focus().map(|f| form.items[f].id)
    };
    assert_eq!(focused(&s), Some("interface"), "the rebuild keeps the focus");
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
    assert_eq!(classic[at], appearancepage::classic_default(), "no key: the default row");
    let mut got = Settings::default();
    let mut s = with(&got);
    let brick = classic.iter().position(|n| n == "Brick").expect("Brick is a Classic scheme");
    pick(&mut s, &mut got, p, appearancepage::CLASSIC_SCHEME, brick);
    assert_eq!(got.color_scheme, "Brick");
    let standard = classic.iter().position(|n| n == appearancepage::classic_default()).unwrap();
    pick(&mut s, &mut got, p, appearancepage::CLASSIC_SCHEME, standard);
    assert_eq!(got.color_scheme, "", "the default row writes no key");
    let (glass, at) = rows(&under("glass"), p, appearancepage::GLASS_COLOR);
    assert_eq!(
        glass.len(),
        reprisekit::glass::swatch_names().count() + 1,
        "a swatch row each, then Custom..."
    );
    assert_eq!(glass.last(), Some(&tr!("appearancepage-custom")));
    assert_eq!((glass[0].as_str(), at), ("Sky", 0));
    let named: Vec<String> =
        reprisekit::glass::swatch_names().map(|n| n[..1].to_uppercase() + &n[1..]).collect();
    assert_eq!(glass[..named.len()], named[..], "each swatch row is its name capitalised");
    let (blue, _) = rows(&under("blue"), p, appearancepage::BLUE_SCHEME);
    let named: Vec<&str> = reprisekit::blue::Variant::ALL.iter().map(|v| v.name()).collect();
    assert_eq!(blue, named, "each Blue row reads as its variant's name");
}

#[test]
fn high_contrast_schemes_follow_the_others() {
    let s = built();
    let (rows, _) = rows(&s, Page::Appearance, appearancepage::CLASSIC_SCHEME);
    let n = rows.len();
    assert_eq!(
        &rows[n - 4..],
        ["High Contrast #1", "High Contrast #2", "High Contrast Black", "High Contrast White"]
    );
    let rest: Vec<&str> =
        reprisekit::schemes::names().filter(|n| !n.starts_with("High Contrast")).collect();
    assert_eq!(&rows[..n - 4], rest.as_slice());
}

#[test]
fn a_custom_glass_colour_keeps_its_row() {
    let p = Page::Appearance;
    let mut got =
        crate::model::load("[appearance]\ninterface = \"glass\"\n[glass]\ncolor = \"#102030\"\n");
    let mut s = with(&got);
    let (list, at) = rows(&s, p, appearancepage::GLASS_COLOR);
    assert_eq!((list.last().cloned(), at), (Some(tr!("appearancepage-custom")), list.len() - 1));
    let untouched = got.clone();
    read_one(&s, "interface", &mut got);
    assert_eq!(got, untouched, "an untouched sheet writes nothing");
    pick(&mut s, &mut got, p, appearancepage::GLASS_COLOR, 3);
    assert_eq!(got.glass_color, "leaf");
    assert_eq!(rows(&s, p, appearancepage::GLASS_COLOR).0.len(), list.len(), "Custom stays");
    pick(&mut s, &mut got, p, appearancepage::GLASS_COLOR, list.len() - 1);
    assert_eq!(got.glass_color, "#102030");
}

#[test]
fn the_backdrop_rows_grey_without_transparency() {
    let p = Page::Appearance;
    let mut got = Settings { interface: "glass".into(), ..Settings::default() };
    let mut s = with(&got);
    let rows =
        ["glass_fast_drag", "glass_blur_frames", "glass_streaks", "blur_label", "glass_blur"];
    for id in rows {
        assert!(enabled_on(&s, p, id), "{id}");
    }
    tick(&mut s, &mut got, p, "glass_transparency", false);
    assert!(!got.glass_transparency);
    for id in rows {
        assert!(!enabled_on(&s, p, id), "opaque glass has no backdrop for {id}");
    }
}

#[test]
fn the_opaque_when_maximized_row_greys_without_transparency_except_under_onyx() {
    let p = Page::Appearance;
    let mut got =
        Settings { interface: "glass".into(), glass_transparency: false, ..Settings::default() };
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
    let mut got = Settings { interface: "glass".into(), ..Settings::default() };
    let mut s = with(&got);
    for (row, on) in [(1, false), (2, false), (0, true)] {
        pick(&mut s, &mut got, p, "glass_material", row);
        assert_eq!(enabled_on(&s, p, "glass_streaks"), on, "{} glass", got.glass_material);
        assert!(enabled_on(&s, p, "glass_blur"), "{}", got.glass_material);
    }
}

#[test]
fn the_blur_trackbar_starts_at_blur_1() {
    let p = Page::Appearance;
    let mut got = Settings { interface: "glass".into(), ..Settings::default() };
    let mut s = with(&got);
    let Some(Control::TrackBar(t)) = s.pages[p.index()].item("glass_blur").map(|i| &i.control)
    else {
        panic!("a blur trackbar");
    };
    assert_eq!((t.pos, t.count), (1, 5), "the default blur 2 of 1..5");
    if let Some(Control::TrackBar(t)) =
        s.pages[p.index()].item_mut("glass_blur").map(|i| &mut i.control)
    {
        t.set(0);
    }
    read_one(&s, "glass_blur", &mut got);
    assert_eq!(got.glass_blur, 1, "the leftmost position is blur 1");
}

#[test]
fn the_start_button_glow_trackbar_writes_orb_glow() {
    let p = Page::Taskbar;
    let mut got = Settings { interface: "glass".into(), glass_orb_glow: 70, ..Settings::default() };
    let mut s = with(&got);
    let Some(Control::TrackBar(t)) = s.pages[p.index()].item("glass_orb_glow").map(|i| &i.control)
    else {
        panic!("a Start button glow trackbar");
    };
    assert_eq!((t.pos, t.count), (70, 101), "70 of 0..100");
    for v in [0, 50, 100] {
        if let Some(Control::TrackBar(t)) =
            s.pages[p.index()].item_mut("glass_orb_glow").map(|i| &mut i.control)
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
        form::draw(&mut c, &text, &Theme::default().paint(), &s.pages[p.index()], false, px);
        c
    };
    let drawn_in_pending = |s: &PropSheet, got: &Settings| match &s.pages[p.index()]
        .item(appearancepage::SAMPLE)
        .unwrap()
        .control
    {
        Control::Sample { theme: Theme { look: Look::Styled(a), .. }, .. } => {
            Arc::ptr_eq(a, &glass::style(&appearancepage::glass(got)))
        }
        _ => panic!("a Glass sample"),
    };
    let mut got = Settings { interface: "glass".into(), ..Settings::default() };
    let mut s = with(&got);
    let before = draw(&s);
    pick(&mut s, &mut got, p, appearancepage::GLASS_COLOR, 3);
    assert_eq!(got.glass_color, "leaf");
    assert!(drawn_in_pending(&s, &got), "the colour");
    assert_ne!(draw(&s).pixels, before.pixels, "a redraw shows the leaf glass");
    if let Some(Control::TrackBar(t)) =
        s.pages[p.index()].item_mut("glass_intensity").map(|i| &mut i.control)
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
    let desktop =
        |s: &PropSheet| match &s.pages[p.index()].item(appearancepage::SAMPLE).unwrap().control {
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
    assert_eq!(desktop(&s), Some(ruby.to_string()), "light, in the ruby glass");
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
    let desktop =
        |s: &PropSheet| match &s.pages[p.index()].item(appearancepage::SAMPLE).unwrap().control {
            Control::Sample { desktop, .. } => desktop.map(|b| b.to_string()),
            _ => panic!("the sample"),
        };
    let mut got = Settings { interface: "blue".into(), ..Settings::for_interface("blue") };
    let mut s = with(&got);
    assert_eq!(desktop(&s).as_deref(), Some("tarn/blue"), "light, on Blue's own wallpaper");
    got.mode = "dark".into();
    appearancepage::show_mode_face(&mut s, &got);
    assert_eq!(desktop(&s).as_deref(), Some("tarn/night"), "dark");
    got.wallpaper = "reprise:terraces/harvest".into();
    follow(&mut s, &got);
    assert_eq!(desktop(&s).as_deref(), Some("terraces/harvest"), "a picked built-in");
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
        form::draw(&mut c, &text, &Theme::default().paint(), &s.pages[p.index()], false, px);
        c
    };
    let s = with(&Settings { color_scheme: "Brick".into(), ..Settings::default() });
    let r = s.on_page(appearancepage::SAMPLE_RECT);
    let brick = reprisekit::schemes::scheme("Brick").expect("Brick is a Classic scheme");
    assert_eq!(draw(&s).get(r.x + 3, r.y + 3), brick.background.argb());
    let g = with(&Settings {
        interface: "glass".into(),
        background: "#102030".into(),
        ..Settings::default()
    });
    assert_eq!(draw(&g).get(r.x + 3, r.y + 3), Color::rgb(0x10, 0x20, 0x30).argb());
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
    let s = with(&Settings { wallpaper: "/w/a.png".into(), ..Settings::default() });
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
    assert!(enabled_on(&s, p, backgroundpage::EXTENSIONS), "Explorer still reads the key");
}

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
    pick(&mut s, &mut got, Page::Appearance, appearancepage::CLASSIC_SCHEME, brick);
    assert_eq!(colour(&s), reprisekit::schemes::scheme("Brick").unwrap().background);
    let s = with(&Settings { background: "#336699".into(), ..Settings::default() });
    assert_eq!(colour(&s), Color::rgb(0x33, 0x66, 0x99));
}

#[test]
fn the_monitor_shows_the_colour_then_the_picture_and_keeps_it_while_the_next_is_read() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let at = Page::Background.index();
    let mut want = Settings { background: "#102030".into(), ..Settings::default() };
    let mut s = with(&want);
    let r = s.on_page(backgroundpage::MONITOR_RECT);
    let (sx, sy, _, _) = reprisekit::classic::assets::MONITOR_SCREEN;
    let at_screen = |s: &PropSheet, x: i32, y: i32| {
        let mut c = Canvas::new(s.size.0 as u32, s.size.1 as u32);
        form::draw(&mut c, &text, &Theme::default().paint(), &s.pages[at], false, px);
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
    let pic =
        backgroundpage::Picture { path: "/w/red.png".into(), canvas: Some(red), source_w: 960 };
    backgroundpage::show(&mut s.pages[at], &want, "/w/red.png", Some(&pic), None, false);
    assert_eq!(at_screen(&s, 76, 56), 0xFFFF_0000, "the middle of the screen");
    assert_eq!(at_screen(&s, 2, 2), bg, "the colour round a centred picture");
    want.wallpaper = "/w/blue.png".into();
    backgroundpage::show(&mut s.pages[at], &want, "/w/blue.png", Some(&pic), None, true);
    assert_eq!(at_screen(&s, 76, 56), 0xFFFF_0000, "red stays while blue is decoded");
    backgroundpage::show(&mut s.pages[at], &want, "", None, None, true);
    assert_eq!(at_screen(&s, 76, 56), 0xFFFF_0000, "red stays while a slideshow folder is listed");
    backgroundpage::show(&mut s.pages[at], &want, "/w/blue.png", Some(&pic), None, false);
    assert_eq!(at_screen(&s, 76, 56), bg, "blue did not decode: the colour");
}

#[test]
fn the_default_family_shows_whole_in_the_family_box() {
    let s = built();
    let cut = Area::shown(&s, (s.size.0, s.size.1 - 100));
    assert!(cut.under_min() > 0, "a window cut short narrows the column");
    let over = reprisekit::interfaces::overflows(|i, theme, text| {
        let family = Settings::for_interface(i.name()).font_family;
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
    assert_eq!((got.gtk_theme.as_str(), got.qt_platform_theme.as_str()), ("auto", "auto"));
    let odd = Settings {
        gtk_theme: "Gone".into(),
        qt_platform_theme: "lxqt".into(),
        ..Settings::default()
    };
    let mut got = Settings::default();
    read_all(&with(&odd), &mut got);
    assert_eq!((got.gtk_theme.as_str(), got.qt_platform_theme.as_str()), ("Gone", "lxqt"));
}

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
    assert_eq!((got.gtk_theme.as_str(), got.qt_platform_theme.as_str()), ("reprise", "reprise"));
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
    for (name, f) in
        [("a column too narrow", form(100, SMOOTH_W)), ("a long label", form(200, SMOOTH_W + 1))]
    {
        for id in ["subpixel_label", "font_subpixel", "contrast_label", "font_contrast"] {
            assert_eq!(placed(&f, id), placed(&narrow, id), "{name}: {id} sits on its own row");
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
        assert!(w <= SMOOTH_W, "{i:?}: Smooth the edges is {w} px, its room {SMOOTH_W}");
    }
}

#[test]
fn the_icon_theme_list_shows_names_and_saves_folder_ids() {
    let want = Settings { icon_theme: "hicolor".into(), ..Settings::default() };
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
    let want = Settings { icon_theme: "gone".into(), ..Settings::default() };
    let mut sheet = with(&want);
    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!(got.icon_theme, "gone");
    let page = &mut sheet.pages[Page::FontsAndIcons.index()];
    let item = page.item_mut("icon_theme").expect("the theme combo");
    let field = item.rect;
    let Control::Combo(c) = &mut item.control else { panic!("the theme combo") };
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
fn the_water_style_greys_while_water_is_off() {
    let mut s = built();
    let mut want = Settings { wallpaper_water: "off".into(), ..Settings::default() };
    follow(&mut s, &want);
    assert!(!enabled_on(&s, Page::Background, WATER_STYLE), "greyed while off");
    assert!(!enabled_on(&s, Page::Background, "water_note"));
    for (style, stirs) in [("calm", false), ("ink", true), ("rain", false)] {
        want.wallpaper_water = style.into();
        follow(&mut s, &want);
        assert!(enabled_on(&s, Page::Background, WATER_STYLE), "{style}");
        assert_eq!(enabled_on(&s, Page::Background, "water_note"), stirs, "{style}");
    }
    write_forms(&mut s, &want);
    let page = &s.pages[Page::Background.index()];
    assert_eq!(page.combo_selected(WATER_STYLE), Some(2), "Rain is the third row");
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
    let mut got =
        Settings { desktop_widgets: vec!["meter".into(), "clock".into()], ..Settings::default() };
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

/// All monitors picked, the second, everywhere with four desktops, and a long make and model cut
/// before its connector.
#[test]
fn the_use_for_row_with_monitors_pins_its_pixels_at_scale_1_and_2() {
    use crate::backgroundpage::{USE_FOR, follow, follow_use_for, page};
    let form_for = |monitors: &[backgroundpage::Monitor], desktops: i64, pick: usize| {
        let mut f = page(crate::pages::Area::MIN);
        let s = Settings { desktops, ..Settings::default() };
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
    let rows: Vec<[u64; 3]> =
        (states.iter()).flat_map(|f| [row_pins_at(f, row, 1), row_pins_at(f, row, 2)]).collect();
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
    pick(&mut s, &mut got, p, appearancepage::GLASS_COLOR, reprisekit::glass::SWATCHES.len());
    assert_eq!(got.glass_color, "#336699");
    assert_eq!(got.glass_intensity, 11, "Custom keeps the slider");
    assert_eq!(shown(&s), 11);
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
        assert!(s.pages[Page::Appearance.index()].item(id).is_none(), "{interface}");
    }
}

#[test]
fn glass_picks_a_high_contrast_scheme_and_greys_the_glass_rows() {
    let p = Page::Appearance;
    let id = appearancepage::CONTRAST;
    let mut got = Settings { interface: "glass".into(), ..Settings::default() };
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
        assert!(!enabled_on(&s, p, row), "{row} greys with the backdrop rows");
    }
    pick(&mut s, &mut got, p, id, 0);
    assert_eq!(got.color_scheme, "");
    for row in glassy {
        assert!(enabled_on(&s, p, row), "{row} is back");
    }
    let brick = Settings { color_scheme: "Brick".into(), ..got.clone() };
    assert_eq!(rows(&with(&brick), p, id).1, 0, "a Classic scheme shows as None");
    assert_eq!(appearancepage::glass(&brick).contrast, None);
}

/// From Interface down, without the sheet's buttons.
fn appearance_tab_order(s: &mut PropSheet) -> Vec<&'static str> {
    let form = &mut s.pages[Page::Appearance.index()];
    form.focus_id("interface");
    let mut order = vec!["interface"];
    while form.tab_no_wrap(false) {
        order.push(form.items[form.focus().unwrap()].id);
    }
    order.retain(|id| ![form::OK, form::CANCEL, propsheet::APPLY, propsheet::RESTORE].contains(id));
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
        let at: Vec<(i32, i32)> =
            (order.iter()).map(|id| rect(&s, Page::Appearance, id)).map(|r| (r.y, r.x)).collect();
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
