use super::*;

#[test]
fn glass_in_a_high_contrast_scheme_looks_as_dark_as_the_scheme_in_either_mode() {
    let parse = |scheme: &str, mode: &str| {
        let text = format!(
            "[appearance]\ninterface = \"glass\"\nmode = \"{mode}\"\ncolor_scheme = \"{scheme}\"\n"
        );
        Config::parse(&text).unwrap()
    };
    assert!(!parse("High Contrast White", "dark").looks_dark());
    assert!(parse("High Contrast Black", "light").looks_dark());
    assert!(parse("Brick", "dark").looks_dark(), "without one, the mode");
}

#[test]
fn glass_wears_a_high_contrast_scheme_and_ignores_any_other() {
    use reprisekit::glass::contrast::Contrast;
    let glass = |scheme: &str| {
        let text = format!("[appearance]\ninterface = \"glass\"\ncolor_scheme = \"{scheme}\"\n");
        Config::parse(&text).unwrap()
    };
    let c = glass("High Contrast White");
    assert_eq!(c.glass.contrast, Some(Contrast::White));
    assert_eq!(c.theme.colors, Contrast::White.colors());
    assert!(!c.glass.see_through(), "nothing blurs behind it");
    assert!(c.glass.transparency, "the transparency setting is kept");
    let dark = Config::parse(
        "[appearance]\ninterface = \"glass\"\nmode = \"dark\"\ncolor_scheme = \"High Contrast #2\"\n",
    )
    .unwrap();
    assert_eq!(dark.theme.colors, Contrast::Two.colors(), "dark mode keeps it");
    assert_eq!(glass("Brick").glass.contrast, None);
    let classic = Config::parse("[appearance]\ncolor_scheme = \"High Contrast Black\"\n").unwrap();
    assert_eq!(classic.glass.contrast, None, "Classic wears it as its own scheme");
}

#[test]
fn a_scheme_of_another_interface_is_an_error() {
    assert_eq!(
        Config::parse("[appearance]\ninterface = \"blue\"\ncolor_scheme = \"Brick\"\n").err(),
        Some("[appearance] color_scheme = \"Brick\" is not a Blue scheme".into())
    );
    assert_eq!(
        Config::parse("[appearance]\ncolor_scheme = \"Olive Green\"\n").err(),
        Some("[appearance] color_scheme = \"Olive Green\" is not a Classic scheme".into())
    );
}

#[test]
fn blue_interface_rebases_metrics_and_colors() {
    let c = Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    assert_eq!(c.interface, Interface::Blue);
    assert_eq!(c.theme.metrics.caption_height, 26);
    assert_eq!(
        c.theme.colors.background,
        reprisekit::blue::Variant::Blue.scheme().system.background
    );
    assert!(matches!(c.theme.look, reprisekit::look::Look::Styled(_)));
}

#[test]
fn user_metrics_apply_over_the_blue_base() {
    let c = Config::parse(
        "[appearance]\ninterface = \"blue\"\n[metrics]\nframe_width = 6\n[colors]\nbackground = \"#102030\"\n",
    )
    .unwrap();
    assert_eq!(c.theme.metrics.frame_width, 6);
    assert_eq!(c.theme.metrics.caption_height, 26);
    assert_eq!(c.theme.colors.background, Color::rgb(0x10, 0x20, 0x30));
}

#[test]
fn an_unknown_interface_is_an_error_and_a_lenient_read_runs_classic() {
    let text = "[appearance]\ninterface = \"frosted\"\n";
    let e = "[appearance] interface = \"frosted\" is not classic, blue or glass";
    assert_eq!(Config::parse(text).err().as_deref(), Some(e));
    let (c, dropped) = Config::parse_lenient(text).unwrap();
    assert_eq!(c.interface, Interface::Classic);
    assert_eq!(dropped, [("appearance.interface".to_string(), e.to_string())]);
}

#[test]
fn mode_parses_light_and_dark_and_dark_sets_the_glass_mode() {
    use reprisekit::glass::Mode;
    let dark = Config::parse("[appearance]\nmode = \"dark\"\n").unwrap();
    assert!(dark.dark && !Config::parse("").unwrap().dark);
    assert_eq!(dark.glass.mode, Mode::Dark);
    assert!(!Config::parse("[appearance]\nmode = \"light\"\n").unwrap().dark);
    assert!(
        Config::parse("[appearance]\nmode = \"dim\"\n").is_err(),
        "a mode other than light, dark, night or hours is an error"
    );
}

#[test]
fn mode_night_or_hours_sets_a_schedule_and_starts_light() {
    use super::super::{AppearanceMode, ModeConfig};
    assert_eq!(Config::default().mode, ModeConfig::default());
    let c = Config::parse("[appearance]\nmode = \"night\"\n").unwrap();
    assert_eq!((c.mode.mode, c.dark), (AppearanceMode::Night, false));
    let c = Config::parse(
        "[appearance]\nmode = \"hours\"\ndark_from = \"20:30\"\ndark_to = \"6:15\"\n",
    )
    .unwrap();
    assert_eq!(
        c.mode,
        ModeConfig { mode: AppearanceMode::Hours, from: 20 * 60 + 30, to: 6 * 60 + 15 }
    );
    assert!(Config::parse("[appearance]\ndark_from = \"25:00\"\n").is_err());
    assert!(
        Config::parse("[appearance]\ndark_from = \"07:00\"\n").is_err(),
        "equal to the default dark_to"
    );
}

#[test]
fn glass_mode_keys_still_darken_glass_lose_to_appearance_and_are_named_as_moved() {
    use super::super::AppearanceMode;
    let glass = "[appearance]\ninterface = \"glass\"\n";
    let old = Config::parse(&format!("{glass}[glass]\nmode = \"dark\"\ndark_from = \"21:00\"\n"))
        .unwrap();
    assert!(old.dark);
    assert_eq!(old.mode.from, 21 * 60);
    assert_eq!(old.moved, ["glass.mode", "glass.dark_from"]);
    let classic = Config::parse("[glass]\nmode = \"dark\"\n").unwrap();
    assert!(
        !classic.dark && classic.moved.is_empty(),
        "another interface leaves Glass's keys alone, as before"
    );
    let both = Config::parse(&format!(
        "{glass}mode = \"hours\"\n[glass]\nmode = \"dark\"\ndark_to = \"05:00\"\n"
    ))
    .unwrap();
    assert_eq!(
        (both.mode.mode, both.dark, both.mode.to),
        (AppearanceMode::Hours, false, 5 * 60),
        "[appearance] mode wins; [glass] dark_to fills the key [appearance] leaves out"
    );
    assert_eq!(both.moved, ["glass.mode", "glass.dark_to"]);
    let mixed = Config::parse(&format!(
        "{glass}dark_from = \"22:00\"\n[glass]\ndark_from = \"20:00\"\ndark_to = \"22:00\"\n"
    ))
    .unwrap();
    assert_eq!(
        (mixed.mode.from, mixed.mode.to),
        (22 * 60, 7 * 60),
        "the hours come as a pair from one table"
    );
    assert!(Config::parse("[appearance]\nmode = \"dark\"\n").unwrap().moved.is_empty());
}

#[test]
fn classic_in_dark_mode_wears_the_dark_scheme() {
    let scheme = |n| reprisekit::schemes::scheme(n).unwrap();
    let c = Config::parse("[appearance]\nmode = \"dark\"\ncolor_scheme = \"Brick\"\n").unwrap();
    assert_eq!(c.theme.colors, scheme(super::super::CLASSIC_DARK_SCHEME));
    assert!(c.theme.colors.is_dark());
    let c = Config::parse(
        "[appearance]\nmode = \"dark\"\ncolor_scheme = \"Brick\"\ndark_color_scheme = \"Nord\"\n",
    )
    .unwrap();
    assert_eq!(c.theme.colors, scheme("Nord"));
    let light =
        Config::parse("[appearance]\ncolor_scheme = \"Brick\"\ndark_color_scheme = \"Nord\"\n")
            .unwrap();
    assert_eq!(light.theme.colors, scheme("Brick"), "light wears color_scheme");
    assert!(
        Config::parse("[appearance]\ndark_color_scheme = \"Dim\"\n").is_err(),
        "an unknown dark scheme is an error in light mode too"
    );
    assert!(
        Config::parse("[appearance]\ndark_color_scheme = \"Brick\"\n").is_err(),
        "a light scheme is no dark scheme"
    );
    assert!(
        Config::parse("[appearance]\nmode = \"dark\"\ncolor_scheme = \"Dim\"\n").is_err(),
        "an unknown color_scheme is an error in dark mode too"
    );
    let glass = Config::parse(
        "[appearance]\ninterface = \"glass\"\nmode = \"dark\"\ndark_color_scheme = \"Nord\"\n",
    )
    .unwrap();
    assert_ne!(glass.theme.colors, scheme("Nord"), "Glass ignores the key");
}

#[test]
fn classic_wears_a_high_contrast_scheme_in_either_mode() {
    for name in ["High Contrast #1", "High Contrast White"] {
        let cs = reprisekit::schemes::scheme(name).unwrap();
        let c = Config::parse(&format!(
            "[appearance]\nmode = \"dark\"\ncolor_scheme = {name:?}\ndark_color_scheme = \"Nord\"\n"
        ))
        .unwrap();
        assert_eq!(c.theme.colors, cs, "{name} in dark mode");
        assert_eq!(c.looks_dark(), cs.is_dark(), "{name} looks as dark as itself");
    }
}

#[test]
fn a_dark_classic_caption_reads_over_its_bar_with_or_without_pinned_bars() {
    let schemes = reprisekit::schemes::SCHEMES;
    let rgb = |c: Color| format!("\"#{:02x}{:02x}{:02x}\"", c.r, c.g, c.b);
    for (dark, _) in schemes.iter().filter(|(_, cs)| cs.is_dark()) {
        for (light, cs) in schemes.iter().filter(|(_, cs)| !cs.is_dark()) {
            let head = format!(
                "[appearance]\nmode = \"dark\"\ncolor_scheme = {light:?}\ndark_color_scheme = {dark:?}\n"
            );
            let pins = format!(
                "[colors]\nactive_title = {}\ngradient_active_title = {}\n\
                 inactive_title = {}\ngradient_inactive_title = {}\n",
                rgb(cs.active_title),
                rgb(cs.gradient_active_title),
                rgb(cs.inactive_title),
                rgb(cs.gradient_inactive_title),
            );
            for text in [head.clone(), head + &pins] {
                let c = Config::parse(&text).unwrap().theme.colors;
                let contrast = c.title_text.contrast(c.active_title);
                assert!(
                    contrast >= 4.5,
                    "{dark} over {light}: caption text at least 4.5:1, got {contrast:.1}\n{text}"
                );
            }
        }
    }
    let c =
        Config::parse("[appearance]\nmode = \"dark\"\n[colors]\ninactive_title = \"#808080\"\n")
            .unwrap()
            .theme
            .colors;
    let standard = reprisekit::theme::ColorScheme::default();
    assert_eq!(
        c.inactive_title_text, standard.inactive_title_text,
        "a pinned bar keeps the ink of the scheme it was picked over"
    );
    let dark = reprisekit::schemes::scheme(super::super::CLASSIC_DARK_SCHEME).unwrap();
    assert_eq!(c.title_text, dark.title_text, "an unpinned bar keeps the dark ink");
}

#[test]
fn a_glass_colour_is_a_name_or_a_hex_value() {
    let color = |c: &str| Config::parse(&format!("[glass]\ncolor = {c:?}\n")).unwrap().glass.color;
    assert_eq!(color("sky"), reprisekit::glass::Settings::default().color);
    assert_eq!(color("#102030"), Color::rgb(0x10, 0x20, 0x30));
}

#[test]
fn taskbar_defaults_follow_the_interface() {
    let bar = |i: Interface| {
        let text = format!("[appearance]\ninterface = \"{}\"\n", i.name());
        Config::parse(&text).unwrap().taskbar
    };
    let glass = bar(Interface::Glass);
    assert_eq!(glass.buttons, TaskbarButtons::Combine);
    assert!(glass.pinned && glass.show_desktop_button && glass.peek && !glass.small_icons);
    let classic = TaskbarConfig {
        buttons: TaskbarButtons::WhenFull,
        pinned: false,
        show_desktop_button: false,
        peek: false,
        ..glass
    };
    assert_eq!(bar(Interface::Classic), classic);
    assert_eq!(bar(Interface::Blue), classic, "Blue keeps Classic's taskbar");
}

#[test]
fn onyx_takes_the_small_bar_with_a_labelled_button_per_window() {
    let onyx =
        Config::parse("[appearance]\ninterface = \"glass\"\n[glass]\nstyle = \"onyx\"\n").unwrap();
    let want = TaskbarConfig {
        buttons: TaskbarButtons::Never,
        pinned: false,
        small_icons: true,
        show_desktop_button: false,
        ..TaskbarConfig::default_for(Interface::Glass)
    };
    assert_eq!(onyx.taskbar, want);
    assert_eq!(
        TaskbarConfig::default_for_style(Interface::Glass, reprisekit::glass::Style::Onyx),
        want
    );
    assert_eq!(onyx.theme.metrics.taskbar_height, reprisekit::glass::SMALL_TASKBAR_HEIGHT);
}

#[test]
fn onyx_counts_only_under_glass() {
    for i in [Interface::Classic, Interface::Blue] {
        let c = Config::parse(&format!(
            "[appearance]\ninterface = \"{}\"\n[glass]\nstyle = \"onyx\"\n",
            i.name()
        ))
        .unwrap();
        assert_eq!(c.taskbar, TaskbarConfig::default_for(i), "{i:?}");
    }
}

#[test]
fn taskbar_keys_win_over_onyxs_defaults() {
    let c = Config::parse(
        "[appearance]\ninterface = \"glass\"\n[glass]\nstyle = \"onyx\"\n\
         [taskbar]\nbuttons = \"combine\"\nsmall_icons = false\npinned = true\nshow_desktop_button = true\n",
    )
    .unwrap();
    assert_eq!(c.taskbar, TaskbarConfig::default_for(Interface::Glass));
    assert_eq!(
        c.theme.metrics.taskbar_height,
        reprisekit::interfaces::theme_for(Interface::Glass).metrics.taskbar_height
    );
}

#[test]
fn system_icons_are_on_by_default_and_each_turns_off_once() {
    use reprisekit::trayart::SystemIcon;
    assert!(Config::default().taskbar.icons_off.is_empty());
    let c = Config::parse("[taskbar]\nicons_off = [\"volume\", \"clock\", \"volume\"]\n").unwrap();
    assert_eq!(c.taskbar.icons_off, [SystemIcon::Volume, SystemIcon::Clock]);
    let later = Config::parse("[taskbar]\nicons_off = [\"bell\", \"power\"]\n").unwrap();
    assert_eq!(
        later.taskbar.icons_off,
        [SystemIcon::Power],
        "a name this build does not know is left out"
    );
}

#[test]
fn taskbar_keys_override_the_interface_defaults() {
    let c = Config::parse(
        "[appearance]\ninterface = \"glass\"\n[taskbar]\nbuttons = \"never\"\npeek = false\nsmall_icons = true\n",
    )
    .unwrap();
    assert_eq!(c.taskbar.buttons, TaskbarButtons::Never);
    assert!(!c.taskbar.peek);
    assert!(c.taskbar.small_icons);
    assert!(c.taskbar.pinned, "an absent key keeps Glass's default");
    let c = Config::parse("[taskbar]\nbuttons = \"combine\"\ntray_overflow = true\n").unwrap();
    assert_eq!(c.taskbar.buttons, TaskbarButtons::Combine);
    assert!(c.taskbar.tray_overflow);
    assert!(!c.taskbar.pinned && !c.taskbar.peek);
    let w = Config::parse("[taskbar]\nbuttons = \"when_full\"\n").unwrap();
    assert_eq!(w.taskbar.buttons, TaskbarButtons::WhenFull);
    let g = Config::parse("[taskbar]\nbuttons = \"group\"\n").unwrap();
    assert_eq!(g.taskbar.buttons, TaskbarButtons::Group);
}

#[test]
fn the_taskbar_sits_on_any_edge_position_names() {
    use reprisekit::taskbar::Edge;
    for i in ["classic", "blue", "glass"] {
        let head = format!("[appearance]\ninterface = \"{i}\"\n");
        let c = Config::parse(&head).unwrap();
        assert_eq!(c.taskbar.position, Edge::Bottom, "{i} puts the bar at the bottom");
        let c = Config::parse(&format!("{head}[taskbar]\nposition = \"top\"\n")).unwrap();
        assert_eq!(c.taskbar.position, Edge::Top, "{i} takes the key");
    }
    let c = Config::parse("[taskbar]\nposition = \"bottom\"\n").unwrap();
    assert_eq!(c.taskbar.position, Edge::Bottom);
    let err = Config::parse("[taskbar]\nposition = \"middle\"\n").unwrap_err();
    assert!(err.contains("\"middle\""), "the error names the value: {err}");
    for edge in ["bottom", "top", "left", "right"] {
        assert!(err.contains(edge), "the error names {edge}: {err}");
    }
    assert!(Config::parse("[taskbar]\nposition = 1\n").is_err());
    for (name, edge) in [("left", Edge::Left), ("right", Edge::Right)] {
        let c = Config::parse(&format!("[taskbar]\nposition = \"{name}\"\n")).unwrap();
        assert_eq!(c.taskbar.position, edge, "{name}");
    }
}

#[test]
fn auto_hide_and_its_triggers_take_their_keys() {
    let c = Config::parse(
        "[taskbar]\nauto_hide = true\nreveal_on_edge = false\nreveal_on_keys = false\n\
         reveal_on_attention = false\n[effects]\ntaskbar_hide_ms = 0\n",
    )
    .unwrap();
    assert!(c.taskbar.auto_hide);
    assert!(!c.taskbar.reveal_on_edge && !c.taskbar.reveal_on_keys);
    assert!(!c.taskbar.reveal_on_attention);
    assert_eq!(c.effects.taskbar_hide_ms, 0, "0 hides and shows at once");
    assert!(Config::parse("[taskbar]\nauto_hide = \"yes\"\n").is_err());
    let err = Config::parse("[effects]\ntaskbar_hide_ms = 2001\n").unwrap_err();
    assert!(err.contains("taskbar_hide_ms"), "the error names the key: {err}");
    assert!(Config::parse("[effects]\ntaskbar_hide_ms = -1\n").is_err());
}

#[test]
fn small_icons_under_glass_take_the_small_bars_style() {
    let glass = |b: bool| {
        Config::parse(&format!(
            "[appearance]\ninterface = \"glass\"\n[taskbar]\nsmall_icons = {b}\n"
        ))
        .unwrap()
    };
    let (full, small) = (glass(false), glass(true));
    let settings = &full.glass;
    let style = |c: &Config| match &c.theme.look {
        reprisekit::look::Look::Styled(s) => s.clone(),
        reprisekit::look::Look::Classic => panic!("Glass is a styled look"),
    };
    // A shared, capped cache may rebuild either style in between, so compare
    // pixels rather than pointers.
    let pixels = |s: &std::sync::Arc<reprisekit::style::Style>| {
        s.part(reprisekit::style::Part::Caption).unwrap().atlas.pixels.clone()
    };
    assert_eq!(pixels(&style(&full)), pixels(&reprisekit::glass::style(settings)));
    assert_eq!(
        pixels(&style(&small)),
        pixels(&reprisekit::glass::small_bar_style(settings)),
        "small icons take the small bar's style"
    );
}

#[test]
fn toolkits_default_to_auto_and_resolve_against_the_look() {
    assert_eq!(Config::default().toolkits, ToolkitsConfig::default());
    let auto = &Config::default().toolkits;
    assert_eq!(resolve_gtk_theme(&auto.gtk_theme, false, None), "Adwaita");
    assert_eq!(resolve_gtk_theme(&auto.gtk_theme, true, None), "Adwaita-dark");
    assert_eq!(resolve_qt(&auto.qt_platform_theme, None, false), Some("xdgdesktopportal"));
    assert_eq!(
        resolve_qt(&auto.qt_platform_theme, None, true),
        None,
        "the session's own platform theme stands"
    );
    assert_eq!(
        resolve_qt(&auto.qt_platform_theme, Some("qt6ct"), false),
        Some("qt6ct"),
        "a generated palette under auto is the tool's"
    );
    assert_eq!(
        resolve_qt(&auto.qt_platform_theme, Some("qt6ct"), true),
        None,
        "the session's own platform theme stands over auto's palette"
    );
    assert_eq!(resolve_qt("reprise", Some("qt6ct"), true), Some("qt6ct"));
    let c =
        Config::parse("[toolkits]\ngtk_theme = \"Arc\"\nqt_platform_theme = \"qt6ct\"\n").unwrap();
    assert_eq!(resolve_gtk_theme(&c.toolkits.gtk_theme, true, None), "Arc");
    assert_eq!(resolve_qt(&c.toolkits.qt_platform_theme, None, true), Some("qt6ct"));
    assert!(Config::parse("[toolkits]\nnope = 1\n").is_err());
}

#[test]
fn reprise_resolves_to_what_was_generated_else_as_auto() {
    let c = Config::parse("[toolkits]\ngtk_theme = \"reprise\"\nqt_platform_theme = \"reprise\"\n")
        .unwrap();
    let (gtk, qt) = (&c.toolkits.gtk_theme, &c.toolkits.qt_platform_theme);
    assert_eq!(resolve_gtk_theme(gtk, true, Some("Reprise-alt")), "Reprise-alt");
    assert_eq!(resolve_gtk_theme(gtk, true, None), "Adwaita-dark");
    assert_eq!(resolve_gtk_theme(gtk, false, None), "Adwaita");
    assert_eq!(resolve_qt(qt, Some("qt6ct"), true), Some("qt6ct"));
    assert_eq!(resolve_qt(qt, None, false), Some("xdgdesktopportal"));
    assert_eq!(resolve_qt(qt, None, true), None);
    assert_eq!(
        resolve_gtk_theme("Arc", false, Some("Reprise")),
        "Arc",
        "a named theme ignores the generated one"
    );
}

#[test]
fn an_unset_cursor_falls_back_to_the_session_then_to_default_24() {
    let none = |_: &str| None;
    assert_eq!(CursorConfig::default().resolve(none), ("default".to_string(), 24));
    let session = |k: &str| match k {
        "XCURSOR_THEME" => Some("breeze_cursors".to_string()),
        "XCURSOR_SIZE" => Some("48".to_string()),
        _ => None,
    };
    assert_eq!(CursorConfig::default().resolve(session), ("breeze_cursors".to_string(), 48));
    let set = CursorConfig { theme: "Adwaita".into(), size: 32 };
    assert_eq!(set.resolve(session), ("Adwaita".to_string(), 32));
    let junk = |k: &str| (k == "XCURSOR_SIZE").then(|| "huge".to_string());
    assert_eq!(CursorConfig::default().resolve(junk).1, 24);
}

#[test]
fn the_start_menu_style_follows_the_interface_unless_set() {
    let glass = Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    assert_eq!(glass.startmenu_style, Interface::Glass);
    let classic = Config::parse("").unwrap();
    assert_eq!(classic.startmenu_style, Interface::Classic);
    let blue = Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    assert_eq!(blue.startmenu_style, Interface::Blue);
    let set = Config::parse("startmenu_style = \"classic\"\n[appearance]\ninterface = \"glass\"\n")
        .unwrap();
    assert_eq!(set.startmenu_style, Interface::Classic);
}

#[test]
fn the_second_dialog_font_is_optional() {
    let font = |text: &str| Config::parse(text).unwrap().theme.fonts.shell_dlg;
    assert_eq!(font(""), None);
    assert_eq!(font("[fonts]\nsize_px = 11\n"), None);
    assert_eq!(font("[fonts]\nshell_dlg = \"\"\n"), None);
    assert_eq!(font("[fonts]\nshell_dlg = \"Some Sans\"\n").as_deref(), Some("Some Sans"));
    assert_eq!(
        font("[fonts]\nshell_dlg = \"/opt/fonts/dlg.ttf\"\n").as_deref(),
        Some("/opt/fonts/dlg.ttf")
    );
}

#[test]
fn wallpaper_reads_image_and_position() {
    let c = Config::parse("[wallpaper]\nimage = \"/w/a.jpg\"\nposition = \"tile\"\n").unwrap();
    assert_eq!(c.wallpaper.image.as_deref(), Some(Path::new("/w/a.jpg")));
    assert_eq!(c.wallpaper.position, reprisekit::wallpaper::Position::Tile);
}

#[test]
fn each_desktop_shows_its_own_picture_or_the_main_one() {
    let c = Config::parse(
        "[wallpaper]\nimage = \"/w/a.jpg\"\ndesktops = [\"\", \"reprise:tarn/dusk\", \"/w/c.png\"]\n",
    )
    .unwrap();
    let w = &c.wallpaper;
    assert_eq!(w.desktop(0), None, "an empty entry has no picture of its own");
    assert_eq!(w.for_desktop(0), Some(Path::new("/w/a.jpg")));
    assert_eq!(w.for_desktop(1), Some(Path::new("reprise:tarn/dusk")));
    assert_eq!(w.for_desktop(2), Some(Path::new("/w/c.png")));
    assert_eq!(w.for_desktop(3), Some(Path::new("/w/a.jpg")), "past the list");
    let none = Config::parse("[wallpaper]\nimage = \"\"\ndesktops = [\"/w/b.jpg\"]\n").unwrap();
    assert_eq!(none.wallpaper.for_desktop(0), Some(Path::new("/w/b.jpg")));
    assert_eq!(none.wallpaper.for_desktop(1), None, "the colour alone");
}

#[test]
fn desktop_pictures_are_checked_like_the_main_one() {
    let e = Config::parse("[wallpaper]\ndesktops = [\"reprise:lake\"]\n").unwrap_err();
    assert!(e.contains("wallpaper.desktops"), "{e}");
    let many = format!("[wallpaper]\ndesktops = [{}]\n", vec!["\"\""; 17].join(", "));
    assert!(Config::parse(&many).is_err(), "17 entries for 16 desktops");
}

#[test]
fn glass_in_a_high_contrast_scheme_has_no_default_wallpaper() {
    let glass = Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    assert!(glass.wallpaper.image.is_some(), "Glass's own built-in");
    for name in ["High Contrast White", "High Contrast Black"] {
        let scheme = format!("[appearance]\ninterface = \"glass\"\ncolor_scheme = \"{name}\"\n");
        let c = Config::parse(&scheme).unwrap();
        assert_eq!(c.wallpaper.image, None, "{name}: the desktop is the scheme's colour");
        let c = Config::parse(&format!("{scheme}[wallpaper]\nimage = \"/w/a.jpg\"\n")).unwrap();
        assert_eq!(
            c.wallpaper.image.as_deref(),
            Some(Path::new("/w/a.jpg")),
            "{name}: a picture that is set stays"
        );
    }
}

/// A built-in leaves `position` to the picture files a slideshow, a desktop or a monitor shows;
/// the compositor draws the built-in itself at the screen's size.
#[test]
fn wallpaper_reads_a_builtin_and_keeps_the_position_for_picture_files() {
    let c = Config::parse("[wallpaper]\nimage = \"reprise:terraces/frost\"\nposition = \"tile\"\n")
        .unwrap();
    assert_eq!(c.wallpaper.image.as_deref(), Some(Path::new("reprise:terraces/frost")));
    assert_eq!(c.wallpaper.position, reprisekit::wallpaper::Position::Tile);
    let blue = Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    assert!(blue.wallpaper.image.is_some(), "Blue's own built-in");
    assert_eq!(blue.wallpaper.position, reprisekit::wallpaper::Position::Fill);
    let c = Config::parse("[wallpaper]\nimage = \"reprise:reeded/hue-30-dark\"\n").unwrap();
    assert_eq!(c.wallpaper.image.as_deref(), Some(Path::new("reprise:reeded/hue-30-dark")));
}

#[test]
fn wallpaper_refuses_a_builtin_it_does_not_have() {
    for (bad, says) in [
        ("reprise:lake", "no built-in wallpaper \"lake\""),
        ("reprise:tarn/noon", "tarn has no variant \"noon\""),
        ("reprise:tarn/hue-20", "tarn has no variant"),
        ("reprise:flow/hue-400", "flow has no variant"),
    ] {
        let e = Config::parse(&format!("[wallpaper]\nimage = \"{bad}\"\n")).unwrap_err();
        assert!(e.contains("wallpaper.image") && e.contains(says), "{bad}: {e}");
    }
}

#[test]
fn wallpaper_defaults_to_each_interfaces_own() {
    let image = |toml: &str| Config::parse(toml).unwrap().wallpaper.image;
    assert_eq!(image(""), None, "Classic keeps its desktop colour");
    assert_eq!(
        image("[appearance]\ninterface = \"blue\"\n"),
        Some(PathBuf::from("reprise:tarn/blue"))
    );
    assert_eq!(
        image("[appearance]\ninterface = \"blue\"\nmode = \"dark\"\n"),
        Some(PathBuf::from("reprise:tarn/night")),
        "Blue's lake turns to night in dark mode"
    );
    let glass = image("[appearance]\ninterface = \"glass\"\n").unwrap();
    assert!(glass.to_str().unwrap().starts_with("reprise:flow/hue-"), "{glass:?}");
    assert_ne!(
        image("[appearance]\ninterface = \"glass\"\n[glass]\ncolor = \"ruby\"\n"),
        Some(glass),
        "another glass colour, another tint"
    );
    assert_eq!(
        image("[appearance]\ninterface = \"glass\"\n[glass]\nmode = \"dark\"\n"),
        Some(PathBuf::from("reprise:flow/night"))
    );
    assert_eq!(
        image("[appearance]\nmode = \"dark\"\n[wallpaper]\nimage = \"reprise:flow/glass\"\n"),
        Some(PathBuf::from("reprise:flow/night"))
    );
    assert_eq!(
        image("[appearance]\ninterface = \"blue\"\n[wallpaper]\nimage = \"/w/a.jpg\"\n"),
        Some(PathBuf::from("/w/a.jpg"))
    );
    assert_eq!(image("[appearance]\ninterface = \"glass\"\n[wallpaper]\nimage = \"\"\n"), None);
}

#[test]
fn wallpaper_image_expands_home_and_empty_is_none() {
    let home = Some(std::ffi::OsStr::new("/home/u"));
    assert_eq!(
        wallpaper_image("~/Pictures/a.png", home),
        Ok(Some(PathBuf::from("/home/u/Pictures/a.png")))
    );
    assert!(wallpaper_image("~/a.png", None).is_err());
    assert_eq!(wallpaper_image("", home), Ok(None));
    assert_eq!(wallpaper_image("/w/a.png", home), Ok(Some(PathBuf::from("/w/a.png"))));
    let c = Config::parse("[wallpaper]\nimage = \"\"\n").unwrap();
    assert_eq!(c.wallpaper.image, None);
}

#[test]
fn an_output_shows_its_own_picture_and_position_else_the_wallpapers() {
    let c = Config::parse(
        "[wallpaper]\nimage = \"/w/a.jpg\"\nposition = \"tile\"\n\
         [[outputs]]\nname = \"DP-1\"\nwallpaper = \"/w/b.png\"\nwallpaper_position = \"center\"\n\
         [[outputs]]\nname = \"HDMI-A-1\"\nwallpaper = \"reprise:tarn/dusk\"\n\
         [[outputs]]\nname = \"eDP-1\"\nwallpaper_position = \"fit\"\n\
         [[outputs]]\nname = \"DP-2\"\nwallpaper = \"\"\nscale = 2\n",
    )
    .unwrap();
    let w = &c.wallpaper;
    assert_eq!(w.output_image("DP-1"), Some(Path::new("/w/b.png")));
    assert_eq!(w.position_for("DP-1"), reprisekit::wallpaper::Position::Center);
    assert_eq!(w.output_image("HDMI-A-1"), Some(Path::new("reprise:tarn/dusk")));
    assert_eq!(
        w.position_for("HDMI-A-1"),
        reprisekit::wallpaper::Position::Tile,
        "the main position"
    );
    assert_eq!(w.output_image("eDP-1"), None, "a position alone");
    assert_eq!(w.position_for("eDP-1"), reprisekit::wallpaper::Position::Fit);
    assert_eq!(w.output_image("DP-2"), None, "\"\" is the main picture");
    assert_eq!(w.output_image("DP-3"), None, "an output without an entry");
    assert_eq!(w.position_for("DP-3"), reprisekit::wallpaper::Position::Tile);
    assert_eq!(w.outputs.len(), 3, "DP-2 sets neither key");
    assert_eq!(c.scale_for_output_name("DP-2"), Some(2.0));
}

#[test]
fn an_output_with_wallpaper_none_shows_no_picture() {
    let c = Config::parse(
        "[wallpaper]\nimage = \"/w/a.jpg\"\n[[outputs]]\nname = \"DP-1\"\nwallpaper = \"none\"\n",
    )
    .unwrap();
    let own = &c.wallpaper.outputs[..];
    assert!(matches!(own, [o] if o.plain && o.image.is_none()), "{own:?}");
}

#[test]
fn a_bad_output_wallpaper_is_left_out_and_keeps_the_outputs_other_keys() {
    let c = Config::parse(
        "[[outputs]]\nname = \"DP-1\"\nscale = 2\nwallpaper = \"reprise:lake\"\n\
         wallpaper_position = \"zoom\"\n",
    )
    .unwrap();
    assert_eq!(c.wallpaper.output_image("DP-1"), None);
    assert!(c.wallpaper.outputs.is_empty());
    assert_eq!(c.scale_for_output_name("DP-1"), Some(2.0));
}

#[test]
fn an_output_s_glass_built_in_resolves_like_the_main_one() {
    let c = Config::parse(
        "[appearance]\nmode = \"dark\"\n[[outputs]]\nname = \"DP-1\"\nwallpaper = \"reprise:flow/glass\"\n",
    )
    .unwrap();
    assert_eq!(c.wallpaper.output_image("DP-1"), Some(Path::new("reprise:flow/night")));
}

#[test]
fn onyx_is_opaque_when_maximized_unless_the_file_says_otherwise() {
    let opaque = |text: &str| Config::parse(text).unwrap().glass.opaque_when_maximized;
    assert!(!opaque(""), "Glass: glass when maximized");
    assert!(opaque("[glass]\nstyle = \"onyx\"\n"), "Onyx: opaque");
    assert!(
        !opaque("[glass]\nstyle = \"onyx\"\nopaque_when_maximized = false\n"),
        "Onyx, set false"
    );
    assert!(opaque("[glass]\nopaque_when_maximized = true\n"), "Glass, set true");
}
