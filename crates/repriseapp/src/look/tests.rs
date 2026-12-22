use super::*;

#[test]
fn theme_from_env_with_no_interface_is_the_default_theme() {
    assert_eq!(
        theme_from_env(None, None, None, GlassKeys::default(), None),
        Theme::default(),
        "no REPRISE_INTERFACE and no REPRISE_COLORS must give Theme::default()"
    );
}

#[test]
fn theme_from_env_with_blue_takes_the_blue_style() {
    let t = theme_from_env(Some("blue"), None, None, GlassKeys::default(), None);
    let blue = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    assert_eq!(
        t.colors, blue.colors,
        "blue interface with no REPRISE_COLORS must keep Blue's own colours"
    );
    assert!(
        matches!(t.look, reprisekit::look::Look::Styled(_)),
        "blue interface must draw through the styled look"
    );
}

#[test]
fn theme_from_env_picks_the_blue_variant() {
    use reprisekit::blue::Variant;
    use reprisekit::interfaces::blue_theme;
    for v in Variant::ALL {
        let t = theme_from_env(
            Some("blue"),
            Some(v.as_str()),
            None,
            GlassKeys::default(),
            None,
        );
        assert_eq!(t.look, blue_theme(v).look, "{v:?}");
        assert_eq!(t.colors, blue_theme(v).colors, "{v:?}");
    }
    for unknown in [None, Some("green"), Some("Silver")] {
        assert_eq!(
            theme_from_env(Some("blue"), unknown, None, GlassKeys::default(), None).look,
            blue_theme(Variant::Blue).look,
            "{unknown:?} is navy"
        );
    }
    assert_eq!(
        theme_from_env(
            Some("classic"),
            Some("olive"),
            None,
            GlassKeys::default(),
            None
        ),
        Theme::default(),
        "the variant means nothing outside Blue"
    );
}

#[test]
fn the_mode_picks_dark_glass_and_anything_else_is_light() {
    let dark = theme_from_env(
        Some("glass"),
        None,
        Some("dark"),
        GlassKeys::default(),
        None,
    );
    let light = theme_from_env(Some("glass"), None, None, GlassKeys::default(), None);
    assert_ne!(dark.look, light.look, "dark Glass is another look");
    assert_eq!(dark.look.style().unwrap().name, "glass-dark");
    for odd in [Some("Dark"), Some(""), Some("dim")] {
        assert_eq!(
            theme_from_env(Some("glass"), None, odd, GlassKeys::default(), None).look,
            light.look,
            "{odd:?} is light"
        );
    }
    assert_eq!(
        theme_from_env(
            Some("classic"),
            None,
            Some("dark"),
            GlassKeys::default(),
            None
        )
        .look,
        theme_from_env(Some("classic"), None, None, GlassKeys::default(), None).look,
        "Classic wears its dark in the colours the compositor hands it"
    );
}

#[test]
fn smoked_glass_inks_labels_on_its_glass_white_in_either_mode() {
    for mode in ["light", "dark"] {
        let theme = theme_from_env(
            Some("glass"),
            None,
            Some(mode),
            GlassKeys {
                material: Some("smoked"),
                ..GlassKeys::default()
            },
            None,
        );
        assert_eq!(
            reprisekit::look::ink_on_glass(&theme),
            Some(reprisekit::theme::Color::rgb(0xFF, 0xFF, 0xFF)),
            "{mode}"
        );
    }
    let frosted = theme_from_env(
        Some("glass"),
        None,
        Some("light"),
        GlassKeys::default(),
        None,
    );
    assert_eq!(
        reprisekit::look::ink_on_glass(&frosted),
        Some(reprisekit::theme::Color::rgb(0, 0, 0)),
        "light Frosted inks black"
    );
}

#[test]
fn a_glass_material_change_through_the_portal_relooks() {
    let mut look = Look {
        interface: Some("glass".into()),
        ..Look::default()
    };
    let ink = |l: &Look| reprisekit::look::ink_on_glass(&l.theme());
    let before = ink(&look);
    assert!(look.set(reprisebus::appearance::GLASS_MATERIAL, "smoked".into()));
    assert_ne!(ink(&look), before, "the ink on glass follows");
}

#[test]
fn the_glass_style_picks_onyx_and_an_unknown_one_is_glass() {
    use reprisekit::glass::{Settings, Style};
    let look = |style| {
        theme_from_env(
            Some("glass"),
            None,
            None,
            GlassKeys {
                style,
                ..GlassKeys::default()
            },
            None,
        )
        .look
    };
    let onyx = reprisekit::interfaces::theme_with(
        reprisekit::interface::Interface::Glass,
        Default::default(),
        false,
        &Settings {
            style: Style::Onyx,
            ..Settings::default()
        },
    );
    assert_eq!(look(Some("onyx")), onyx.look);
    assert_ne!(look(Some("onyx")), look(None));
    assert_eq!(
        look(Some("obsidian")),
        look(None),
        "an unknown style is Glass"
    );
}

#[test]
fn a_glass_style_change_through_the_portal_relooks() {
    let mut look = Look {
        interface: Some("glass".into()),
        ..Look::default()
    };
    let before = look.theme().look;
    assert!(look.set(reprisebus::appearance::GLASS_STYLE, "onyx".into()));
    assert_ne!(look.theme().look, before, "the look moves to Onyx");
    assert!(!look.set(reprisebus::appearance::GLASS_STYLE, "onyx".into()));
    assert!(look.set(reprisebus::appearance::GLASS_STYLE, "glass".into()));
    assert_eq!(look.theme().look, before, "and back");
}

#[test]
fn a_mode_change_through_the_portal_relooks() {
    let mut look = Look {
        interface: Some("glass".into()),
        ..Look::default()
    };
    let before = look.theme().look;
    assert!(
        look.set(reprisebus::appearance::MODE, "dark".into()),
        "the change is seen"
    );
    assert_ne!(look.theme().look, before, "and the look moves");
    assert!(
        !look.set(reprisebus::appearance::MODE, "dark".into()),
        "the same value again is no change"
    );
}

#[test]
fn a_new_blue_variant_rebuilds_the_theme() {
    use reprisebus::appearance as a;
    let mut look = Look {
        interface: Some("blue".into()),
        ..Look::default()
    };
    assert!(look.set(a::BLUE_VARIANT, "silver".into()));
    assert!(!look.set(a::BLUE_VARIANT, "silver".into()));
    assert_eq!(
        look.theme().look,
        reprisekit::interfaces::blue_theme(reprisekit::blue::Variant::Silver).look
    );
}

#[test]
fn a_new_second_dialog_font_reaches_the_themes_fonts() {
    use reprisebus::appearance as a;
    let mut look = Look::default();
    assert!(look.set(a::SHELL_DLG, "Tahoma".into()));
    assert!(!look.set(a::SHELL_DLG, "Tahoma".into()));
    assert_eq!(look.theme().fonts.shell_dlg.as_deref(), Some("Tahoma"));
    assert!(look.set(a::SHELL_DLG, String::new()), "unset is a change");
    assert_eq!(look.theme().fonts.shell_dlg, None);
}

#[test]
fn the_same_fonts_share_one_renderer_and_other_fonts_load_another() {
    let fonts = reprisekit::theme::FontConfig::default();
    assert!(Rc::ptr_eq(&text_for(&fonts), &text_for(&fonts)));
    let other = reprisekit::theme::FontConfig {
        family: vec!["DejaVu Sans".into()],
        ..fonts.clone()
    };
    let changed = text_for(&other);
    assert!(Rc::ptr_eq(&changed, &text_for(&other)));
    assert!(!Rc::ptr_eq(&changed, &text_for(&fonts)));
}

#[test]
fn the_configured_font_family_reaches_the_themes_fonts() {
    use reprisebus::appearance as a;
    let mut look = Look::default();
    let default = look.theme().fonts.family;
    assert!(look.set(a::FONT_FAMILY, "DejaVu Sans, Noto Sans".into()));
    assert!(!look.set(a::FONT_FAMILY, "DejaVu Sans,Noto Sans".into()));
    assert_eq!(look.theme().fonts.family, ["DejaVu Sans", "Noto Sans"]);
    assert!(look.set(a::FONT_FAMILY, String::new()), "unset is a change");
    assert_eq!(look.theme().fonts.family, default);
}

#[test]
fn the_configured_antialias_reaches_the_themes_fonts() {
    use reprisebus::appearance as a;
    let mut look = Look::default();
    assert!(!look.theme().fonts.antialias);
    assert!(look.set(a::FONT_ANTIALIAS, "true".into()));
    assert!(!look.set(a::FONT_ANTIALIAS, "true".into()));
    assert!(!look.set(a::FONT_ANTIALIAS, "smooth".into()));
    assert!(look.theme().fonts.antialias);
    assert!(look.set(a::FONT_ANTIALIAS, "false".into()));
    assert!(!look.theme().fonts.antialias);
}

#[test]
fn the_subpixel_setting_follows_its_key() {
    use reprisebus::appearance as a;
    use reprisekit::raster::Subpixel;
    let mut look = Look::default();
    assert_eq!(look.subpixel, Subpixel::Off);
    assert!(look.set(a::FONT_SUBPIXEL, "rgb".into()));
    assert!(!look.set(a::FONT_SUBPIXEL, "rgb".into()));
    assert!(!look.set(a::FONT_SUBPIXEL, "vrgb".into()), "not a setting");
    assert_eq!(look.subpixel, Subpixel::Rgb);
}

#[test]
fn the_text_contrast_setting_follows_its_key() {
    use reprisebus::appearance as a;
    use reprisekit::text::Contrast;
    let mut look = Look::default();
    assert_eq!(look.text_contrast, Contrast::Off);
    assert!(look.set(a::FONT_CONTRAST, "strong".into()));
    assert!(!look.set(a::FONT_CONTRAST, "strong".into()));
    assert!(!look.set(a::FONT_CONTRAST, "high".into()), "not a setting");
    assert_eq!(look.text_contrast, Contrast::Strong);
}

#[test]
fn the_configured_double_click_time_reaches_the_themes_metrics() {
    use reprisebus::appearance as a;
    let mut look = Look::default();
    assert_eq!(look.theme().metrics.double_click_ms, 500);
    assert!(look.set(a::DOUBLE_CLICK_MS, "900".into()));
    assert!(!look.set(a::DOUBLE_CLICK_MS, "900".into()));
    assert!(!look.set(a::DOUBLE_CLICK_MS, "slow".into()));
    assert_eq!(look.theme().metrics.double_click_ms, 900);
}

#[test]
fn a_new_colour_scheme_rebuilds_the_theme_over_the_same_interface() {
    use reprisebus::appearance as a;
    let tokyo = reprisekit::schemes::scheme("Tokyo Night").unwrap();
    let mut look = Look {
        interface: Some("classic".into()),
        ..Look::default()
    };
    assert!(
        look.set(a::COLORS, tokyo.to_env()),
        "a first scheme is a change"
    );
    assert!(
        !look.set(a::COLORS, tokyo.to_env()),
        "the same scheme again is none"
    );
    assert!(!look.set("font", "Tahoma".into()), "an unknown key is none");
    assert_eq!(
        look.theme().colors,
        tokyo,
        "the theme takes Tokyo Night's colours"
    );
    assert!(look.set(a::ICON_THEME, "Papirus".into()));
    assert_eq!(look.icon_theme, "Papirus");
}

#[test]
fn theme_from_env_applies_colors_over_the_blue_style() {
    let t = theme_from_env(
        Some("blue"),
        None,
        None,
        GlassKeys::default(),
        Some("window_text=#010203"),
    );
    let blue = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    assert_eq!(
        t.colors.window_text,
        reprisekit::theme::Color::rgb(1, 2, 3),
        "the REPRISE_COLORS pair must win over Blue's own colour"
    );
    assert_eq!(
        t.colors.button_face, blue.colors.button_face,
        "a colour not named in REPRISE_COLORS must stay Blue's own"
    );
}

#[test]
fn a_maximized_onyx_program_inks_its_glass_labels_light_and_others_keep_their_ink() {
    use reprisekit::look::ink_on_glass;
    let theme = |style, opaque| {
        theme_from_env(
            Some("glass"),
            None,
            Some("light"),
            GlassKeys {
                style: Some(style),
                opaque_max: Some(opaque),
                ..GlassKeys::default()
            },
            None,
        )
    };
    let ink = |t: &Theme, maximized: bool| {
        let mut t = t.clone();
        t.maximized = maximized;
        ink_on_glass(&t).expect("glass inks its labels")
    };
    let lum = |c: reprisekit::theme::Color| u32::from(c.r) + u32::from(c.g) + u32::from(c.b);
    let onyx = theme("onyx", "true");
    let band = ink(&onyx, true);
    assert!(lum(band) > 3 * 0xC0, "light on the navy band: {band:?}");
    assert_ne!(band, ink(&onyx, false), "restored keeps the glass's ink");
    for other in [
        theme("onyx", "false"),
        theme("glass", "true"),
        theme("glass", "false"),
    ] {
        assert_eq!(ink(&other, true), ink(&other, false), "no opaque navy band");
    }
}

#[test]
fn a_glass_colour_or_intensity_change_through_the_portal_relooks() {
    use reprisebus::appearance::{GLASS_COLOR, GLASS_INTENSITY};
    let mut look = Look {
        interface: Some("glass".into()),
        ..Look::default()
    };
    let before = look.theme().look;
    assert!(look.set(GLASS_COLOR, "#000000".into()));
    let black = look.theme().look;
    assert_ne!(black, before, "black glass");
    assert!(look.set(GLASS_INTENSITY, "0".into()));
    assert_ne!(look.theme().look, black, "at intensity 0");
    assert!(look.set(GLASS_COLOR, "#70affc".into()));
    assert!(look.set(GLASS_INTENSITY, "42".into()));
    assert_eq!(look.theme().look, before, "the default again");
}

#[test]
fn a_high_contrast_scheme_through_the_portal_draws_glass_in_it_until_cleared() {
    use reprisebus::appearance::GLASS_CONTRAST;
    let mut look = Look {
        interface: Some("glass".into()),
        ..Look::default()
    };
    let before = look.theme();
    assert!(look.set(GLASS_CONTRAST, "High Contrast Black".into()));
    let black = reprisekit::schemes::scheme("High Contrast Black").unwrap();
    assert_eq!(look.theme().colors, black);
    assert!(look.set(GLASS_CONTRAST, String::new()));
    assert_eq!(look.theme().look, before.look, "plain glass again");
}

#[test]
fn a_malformed_glass_value_keeps_the_default_and_an_out_of_range_intensity_clamps() {
    use reprisebus::appearance::{GLASS_COLOR, GLASS_INTENSITY};
    let glass = |key: &str, value: &str| {
        let mut look = Look {
            interface: Some("glass".into()),
            ..Look::default()
        };
        look.set(key, value.into());
        look.theme().look
    };
    let before = glass(GLASS_COLOR, "#70affc");
    assert_eq!(glass(GLASS_COLOR, "#zz"), before, "a malformed colour");
    assert_eq!(
        glass(GLASS_INTENSITY, "abc"),
        before,
        "a malformed intensity"
    );
    assert_eq!(
        glass(GLASS_INTENSITY, "300"),
        glass(GLASS_INTENSITY, "100"),
        "300 is 100"
    );
    assert_eq!(
        glass(GLASS_INTENSITY, "-1"),
        glass(GLASS_INTENSITY, "0"),
        "-1 is 0"
    );
    assert_ne!(
        glass(GLASS_INTENSITY, "0"),
        before,
        "intensity 0 is not the default"
    );
}

#[test]
fn an_opaque_maximized_change_through_the_portal_relooks() {
    let mut look = Look {
        interface: Some("glass".into()),
        glass_style: Some("onyx".into()),
        ..Look::default()
    };
    let before = look.theme().look;
    assert!(look.set(
        reprisebus::appearance::GLASS_OPAQUE_MAXIMIZED,
        "true".into()
    ));
    assert_ne!(look.theme().look, before);
}

#[test]
fn a_font_landing_s_ping_runs_the_reload_on_the_loop() {
    use smithay_client_toolkit::reexports::calloop::EventLoop;
    let mut lp: EventLoop<'static, u32> = EventLoop::try_new().expect("event loop");
    let ping = landing_ping(&lp.handle(), |reloads: &mut u32| *reloads += 1).expect("a ping");
    let mut reloads = 0;
    lp.dispatch(Some(Duration::ZERO), &mut reloads)
        .expect("dispatch");
    assert_eq!(reloads, 0, "nothing reloads before the wake");
    ping.ping();
    lp.dispatch(Some(Duration::from_secs(5)), &mut reloads)
        .expect("dispatch");
    assert_eq!(reloads, 1, "the wake reloads once");
}

#[test]
fn a_font_that_landed_before_run_reaches_the_program_on_the_first_turn() {
    let mut seen = LANDED_AT_START;
    assert!(
        take_landing(&mut seen, 1),
        "a landing while main built the program is taken"
    );
    assert!(!take_landing(&mut seen, 1), "and taken once");
}

#[test]
fn the_dark_theme_is_the_published_looks_dark_mode_until_the_look_changes() {
    use reprisekit::blue::Variant;
    use reprisekit::interfaces::blue_theme_in;
    assert_eq!(dark_theme(), None, "no look published yet");
    let olive = Look {
        interface: Some("blue".into()),
        blue_variant: Some("olive".into()),
        ..Look::default()
    };
    publish_look(&olive, false);
    let dark = dark_theme().expect("a published look");
    assert_eq!(dark.colors, blue_theme_in(Variant::Olive, true).colors);
    assert_ne!(dark.colors, olive.theme().colors);
    publish_look(&Look::default(), false);
    assert_eq!(
        dark_theme().map(|t| t.colors),
        Some(Theme::default().colors),
        "Classic has no dark mode"
    );
}

#[test]
fn a_dialog_is_sized_for_the_look_and_text_size_the_host_has_now() {
    use reprisekit::interface::Interface;
    for (interface, text_size, want) in [
        (None, 100, Interface::Classic),
        (Some("glass"), 125, Interface::Glass),
        (Some("blue"), 100, Interface::Blue),
        (None, 100, Interface::Classic),
    ] {
        let look = Look {
            interface: interface.map(Into::into),
            text_size,
            ..Look::default()
        };
        publish_look(&look, false);
        let forms = start_forms();
        assert_eq!(reprisekit::interfaces::interface_of(&forms), want);
        assert_eq!(forms.text, look.theme().with_form_text(text_size).text);
        assert_eq!(start_text_size(), text_size, "{want:?}");
        let text = start_text();
        assert!(Rc::ptr_eq(&text, &text_for(&look.theme().fonts)));
        assert!(!text.has_read_fonts(), "until a window measures text");
    }
}

#[test]
fn the_light_theme_is_the_published_looks_light_mode_in_its_own_colours() {
    use reprisekit::blue::Variant;
    use reprisekit::interfaces::blue_theme_in;
    let dark_olive = Look {
        interface: Some("blue".into()),
        blue_variant: Some("olive".into()),
        mode: Some("dark".into()),
        colors: Some(blue_theme_in(Variant::Olive, true).colors.to_env()),
        ..Look::default()
    };
    publish_look(&dark_olive, false);
    let light = light_theme().expect("a published look");
    assert_eq!(light.colors, blue_theme_in(Variant::Olive, false).colors);
    assert_eq!(light.look, blue_theme_in(Variant::Olive, false).look);
}

#[test]
fn there_is_no_light_theme_on_classic_or_a_light_mode() {
    let contrast = reprisekit::schemes::scheme("High Contrast Black").unwrap();
    let classic = Look {
        mode: Some("dark".into()),
        colors: Some(contrast.to_env()),
        ..Look::default()
    };
    publish_look(&classic, false);
    assert!(
        light_theme().is_none(),
        "Classic in a dark scheme keeps its own"
    );
    let light_blue = Look {
        interface: Some("blue".into()),
        mode: Some("light".into()),
        ..Look::default()
    };
    publish_look(&light_blue, false);
    assert!(light_theme().is_none(), "a light mode keeps its own");
}

#[test]
fn the_reduce_motion_key_is_followed() {
    use reprisebus::appearance as a;
    let mut look = Look::default();
    assert!(!look.reduce_motion);
    assert!(look.set(a::REDUCE_MOTION, "true".into()));
    assert!(!look.set(a::REDUCE_MOTION, "true".into()));
    assert!(!look.set(a::REDUCE_MOTION, "yes".into()));
    assert!(look.reduce_motion);
}

#[test]
fn an_interface_or_text_size_change_moves_the_form_layout_and_a_colour_change_keeps_it() {
    use reprisebus::appearance as a;
    use reprisekit::interface::Interface;
    let mut look = Look {
        text_size: 100,
        ..Look::default()
    };
    assert_eq!(look.form_layout(), (100, Interface::Classic));
    for (key, value, want) in [
        (a::INTERFACE, "blue", (100, Interface::Blue)),
        (a::BLUE_VARIANT, "olive", (100, Interface::Blue)),
        (a::INTERFACE, "glass", (100, Interface::Glass)),
        (a::GLASS_MATERIAL, "smoked", (100, Interface::Glass)),
        (a::TEXT_SIZE, "150", (150, Interface::Glass)),
        (a::INTERFACE, "classic", (150, Interface::Classic)),
    ] {
        assert!(look.set(key, value.into()), "{key} {value} is a change");
        assert_eq!(look.form_layout(), want, "after {key} {value}");
    }
}
