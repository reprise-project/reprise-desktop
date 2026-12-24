use super::fields::{GLASS_STYLE, INTERFACE, fields};
use super::shortcuts::default_shortcuts;
use super::*;
use repriseconf::config::Config;

#[test]
fn every_default_the_sheet_shows_reads_back_as_the_compositors() {
    use reprisekit::glass::Style;
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass]
        .map(|i| (i, Style::Glass))
        .into_iter()
        .chain([(Interface::Glass, Style::Onyx)]);
    for (interface, style) in looks {
        let shown = Settings::for_look(interface.as_str(), style.as_str());
        let mut doc = toml_edit::DocumentMut::new();
        for f in fields() {
            let v = f.value(&shown).expect("the sheet leaves no key out");
            // Empty text is the key left out.
            if v.as_str() != Some("") {
                repriseconf::set(&mut doc, f.key(), v).unwrap();
            }
        }
        repriseconf::set(&mut doc, &INTERFACE, interface.as_str().into()).unwrap();
        repriseconf::set(&mut doc, &GLASS_STYLE, style.as_str().into()).unwrap();
        assert_eq!(
            Config::parse(&doc.to_string()),
            Ok(Config::default_for_style(interface, style)),
            "{interface:?} {style:?}: every key written as the sheet shows it parses to the defaults"
        );
    }
}

fn us() -> [(String, String); 1] {
    [("us".into(), String::new())]
}

#[test]
fn the_layout_list_adds_moves_and_removes_through_layout_and_variant() {
    let mut s = Settings::default();
    assert!(s.layouts().is_empty(), "the system default");
    assert!(s.add_layout("us", "", &us()));
    assert_eq!(s.kb_layout, "us", "the system default is not added twice");
    assert!(s.add_layout("hu", "qwerty", &us()));
    assert_eq!(
        (s.kb_layout.as_str(), s.kb_variant.as_str()),
        ("us,hu", ",qwerty")
    );
    assert!(!s.move_layout_up(0));
    assert!(s.move_layout_up(1));
    assert_eq!(
        (s.kb_layout.as_str(), s.kb_variant.as_str()),
        ("hu,us", "qwerty,")
    );
    assert!(!s.move_layout_down(1), "the last stays last");
    assert!(s.move_layout_down(0));
    assert_eq!(
        (s.kb_layout.as_str(), s.kb_variant.as_str()),
        ("us,hu", ",qwerty")
    );
    assert!(s.move_layout_up(1));
    s.remove_layout(0);
    assert_eq!((s.kb_layout.as_str(), s.kb_variant.as_str()), ("us", ""));
    assert!(s.add_layout("de", "", &us()));
    assert!(s.add_layout("fr", "", &us()));
    assert!(s.add_layout("it", "", &us()));
    assert!(!s.add_layout("es", "", &us()), "four at most");
    assert_eq!(s.kb_layout, "us,de,fr,it");
    for _ in 0..4 {
        s.remove_layout(0);
    }
    assert_eq!((s.kb_layout.as_str(), s.kb_variant.as_str()), ("", ""));
}

#[test]
fn the_first_layout_added_keeps_the_system_default_before_it() {
    let mut s = Settings::default();
    assert!(s.add_layout("hu", "", &us()));
    assert_eq!(
        s.layouts(),
        [("us".into(), String::new()), ("hu".into(), String::new())]
    );
    let mut s = Settings::default();
    assert!(s.add_layout("us", "intl", &us()));
    assert_eq!(
        (s.kb_layout.as_str(), s.kb_variant.as_str()),
        ("us,us", ",intl"),
        "another variant of the system layout is a second layout"
    );
    let mut s = Settings::default();
    let two = [("de", "nodeadkeys"), ("us", "")].map(|(l, v)| (l.into(), v.into()));
    assert!(s.add_layout("hu", "", &two));
    assert_eq!(
        (s.kb_layout.as_str(), s.kb_variant.as_str()),
        ("de,us,hu", "nodeadkeys,,"),
        "each of the system's, with its variant"
    );
}

#[test]
fn a_compose_key_pick_adds_its_option_once_and_keeps_the_others() {
    let opts = "grp:alt_shift_toggle,ctrl:nocaps";
    let with = COMPOSE_KEY.set(opts, "compose:ralt");
    assert_eq!(with, "grp:alt_shift_toggle,ctrl:nocaps,compose:ralt");
    assert_eq!(COMPOSE_KEY.set(&with, "compose:ralt"), with);
    assert_eq!(
        COMPOSE_KEY.set(&with, "compose:menu"),
        "grp:alt_shift_toggle,ctrl:nocaps,compose:menu"
    );
    assert_eq!(COMPOSE_KEY.set(&with, ""), opts);
    assert_eq!(COMPOSE_KEY.set("", "compose:ralt"), "compose:ralt");
    assert_eq!(CAPS_LOCK.get(&with), "ctrl:nocaps");
    assert_eq!(COMPOSE_KEY.get(&with), "compose:ralt");
}

#[test]
fn a_compose_option_the_list_lacks_is_the_compose_keys_and_other_options_are_not() {
    let opts = "compose:lwin-altgr, caps:shift";
    assert_eq!(COMPOSE_KEY.get(opts), "compose:lwin-altgr");
    assert_eq!(
        COMPOSE_KEY.set(opts, "compose:ralt"),
        "caps:shift,compose:ralt"
    );
    assert_eq!(CAPS_LOCK.get(opts), "", "caps:shift is no Caps Lock row");
    assert_eq!(
        CAPS_LOCK.set(opts, "caps:escape"),
        "compose:lwin-altgr,caps:shift,caps:escape"
    );
}

/// A commented file with a default key and a non-default one: what `save` must leave alone.
const SAMPLE: &str = "\
# Reprise configuration.

terminal = \"foot\"           # what Super+Return runs
desktop_icons = true          # the default, spelled out

[fonts]
family = [\"Tahoma\", \"DejaVu Sans\"]
size_px = 12

[idle]                        # seconds, 0 disables
lock_after = 0
";

/// Comments above the keys they document, as `config.example.toml` writes them.
const COMMENTED: &str = "\
# Reprise configuration. Every key is optional.

terminal = \"foot\"
# task_manager = \"gnome-system-monitor\"   # default: Task Manager
desktop_icons = false         # the desktop shows no icons

[metrics]
frame_width = 5
# how tall the taskbar is
taskbar_height = 32

[fonts]
size_px = 12
";

fn saved(text: &str, want: &Settings) -> String {
    save(text, want, &load(text)).expect("the sample parses")
}

#[test]
fn effects_defaults_follow_the_files_interface() {
    let classic = load("");
    assert!(!classic.window_animation && !classic.hover_fade);
    assert_eq!(
        (classic.window_open_ms, classic.window_close_ms),
        (250, 200)
    );
    assert_eq!((classic.hover_in_ms, classic.hover_out_ms), (120, 250));
    assert!(!classic.taskbar_slide);
    let glass = load("[appearance]\ninterface = \"glass\"\n");
    assert!(glass.window_animation && glass.hover_fade && glass.taskbar_slide);
}

#[test]
fn the_task_button_slide_is_on_under_every_interface_and_written_only_off() {
    for text in ["", "[appearance]\ninterface = \"blue\"\n"] {
        let mut want = load(text);
        assert!(want.task_button_slide, "{text:?}");
        want.task_button_slide = false;
        let out = saved(text, &want);
        assert!(out.contains("task_button_slide = false"), "{out}");
        assert_eq!(load(&out), want);
        let mut back = want.clone();
        back.task_button_slide = true;
        assert!(!saved(&out, &back).contains("task_button_slide"));
    }
}

#[test]
fn the_lock_screens_animation_is_on_under_every_interface_and_written_only_off() {
    for text in ["", "[appearance]\ninterface = \"glass\"\n"] {
        let mut want = load(text);
        assert!(want.logon_animation, "{text:?}");
        want.logon_animation = false;
        let out = saved(text, &want);
        assert!(out.contains("logon_animation = false"), "{out}");
        assert_eq!(load(&out), want);
        let mut back = want.clone();
        back.logon_animation = true;
        assert!(!saved(&out, &back).contains("logon_animation"));
    }
}

#[test]
fn effects_are_written_against_the_interfaces_defaults() {
    let text = "[appearance]\ninterface = \"glass\"\n";
    let mut want = load(text);
    want.hover_fade = false;
    want.window_open_ms = 400;
    let out = saved(text, &want);
    assert!(out.contains("[effects]"), "{out}");
    assert!(out.contains("hover_fade = false"), "{out}");
    assert!(out.contains("window_open_ms = 400"), "{out}");
    assert!(
        !out.contains("window_animation"),
        "Glass's default stays unwritten: {out}"
    );
    assert_eq!(load(&out), want);
    let base = want.clone();
    want.hover_fade = true;
    want.window_open_ms = 250;
    let out = save(&out, &want, &base).expect("parses");
    assert!(
        !out.contains("hover_fade") && !out.contains("window_open_ms"),
        "{out}"
    );
}

#[test]
fn a_table_whose_last_key_goes_back_to_its_default_goes_too() {
    let text = "[appearance]\ninterface = \"glass\"\n";
    let mut want = load(text);
    want.hover_fade = false;
    let out = saved(text, &want);
    assert!(out.contains("[effects]"), "{out}");
    let base = want.clone();
    want.hover_fade = true;
    let out = save(&out, &want, &base).expect("parses");
    assert_eq!(out, text, "no bare [effects] is left");
}

#[test]
fn save_carries_a_removed_keys_comments_on_to_the_next_key() {
    let mut s = load(COMMENTED);
    s.desktop_icons = true;
    let out = saved(COMMENTED, &s);

    assert_eq!(
        out,
        COMMENTED.replace(
            "desktop_icons = false         # the desktop shows no icons\n",
            ""
        ),
        "byte-identical but for the removed key's own line"
    );
    assert!(out.starts_with("# Reprise configuration. Every key is optional.\n"));
    assert!(out.contains("# task_manager = \"gnome-system-monitor\""));
}

#[test]
fn save_carries_the_comments_of_a_tables_last_key_past_the_table() {
    let mut s = load(COMMENTED);
    s.taskbar_height = 28;
    let out = saved(COMMENTED, &s);

    assert_eq!(
        out,
        COMMENTED.replace("taskbar_height = 32\n", ""),
        "the comment lands above the next table, not in the bin"
    );
}

#[test]
fn save_carries_the_comments_of_the_last_key_in_the_file() {
    let text =
        "[fonts]\nsize_px = 12\n# the font size above is the only key here\nantialias = true\n";
    let mut s = load(text);
    s.font_antialias = false;
    let out = save(text, &s, &load(text)).expect("parses");

    assert_eq!(out, text.replace("antialias = true\n", ""));
}

#[test]
fn save_keeps_a_commented_header_it_leaves_empty() {
    for text in [
        "[icons]\ntheme = \"x\"\n\n[keyboard] # c\n# layout = \"\"\nlayout = \"hu\"\n",
        "[icons]\ntheme = \"x\"\n\n[keyboard]\n# layout = \"\"\nlayout = \"hu\"\n",
        "[keyboard]\n# layout = \"\"\nlayout = \"hu\"\n\n[icons]\ntheme = \"x\"\n",
    ] {
        let mut s = load(text);
        s.kb_layout = Settings::default().kb_layout;
        let out = saved(text, &s);
        assert_eq!(out, text.replace("layout = \"hu\"\n", ""), "{text}");
    }
}

#[test]
fn rebase_takes_the_files_values_and_keeps_the_ones_the_sheet_moved() {
    let base = load("");
    let mut want = base.clone();
    want.sticky_keys = true;
    let edited = "[accessibility]\nmouse_keys = true\nsticky_keys = false\n";
    let fresh = load(edited);
    rebase(&mut want, &base, &fresh);
    assert!(want.mouse_keys, "an untouched value follows the file");
    assert!(want.sticky_keys, "a moved value stays pending");
    let out = save(edited, &want, &fresh).expect("parses");
    assert_eq!(
        out, "[accessibility]\nmouse_keys = true\nsticky_keys = true\n",
        "Apply writes only the moved value"
    );
}

#[test]
fn rebase_takes_the_colours_and_glass_optics_the_sheet_only_shows() {
    let base = load("[appearance]\ninterface = \"glass\"\n");
    let mut want = base.clone();
    let fresh = load(
        "[appearance]\ninterface = \"glass\"\n[colors]\nactive_title = \"#102030\"\n\
         [glass]\ntransmission = [80, 90, 100]\ninactive_lift = 20\n",
    );
    assert_ne!(base, fresh);
    rebase(&mut want, &base, &fresh);
    assert_eq!(want, fresh, "nothing is left to apply");
}

#[test]
fn save_leaves_a_key_an_editor_changed_meanwhile() {
    let opened = "terminal = \"foot\"\n[fonts]\nsize_px = 12\n";
    let base = load(opened);
    let mut want = base.clone();
    want.font_size_px = 14;
    let edited = "terminal = \"kitty\"\n[fonts]\nsize_px = 12\n";

    let out = save(edited, &want, &base).expect("parses");
    assert!(out.contains("terminal = \"kitty\""), "{out}");
    assert!(out.contains("size_px = 14"), "{out}");
}

#[test]
fn save_keeps_glass_blur_rate_when_it_writes_the_glass_table() {
    let text = "[appearance]\ninterface = \"glass\"\n\n[glass]\nblur_rate = 0\nintensity = 30\n";
    let mut want = load(text);
    want.glass_intensity = 75;
    want.glass_fast_drag = false;
    want.glass_blur_frames = false;
    want.glass_orb_glow = 50;

    let out = saved(text, &want);
    assert!(out.contains("blur_rate = 0\n"), "{out}");
    assert!(out.contains("orb_glow = 50"), "{out}");
    assert_eq!(load(&out).glass_orb_glow, 50, "the glow reads back");
    assert!(out.contains("intensity = 75"), "{out}");
    assert!(out.contains("fast_drag = false"), "{out}");
    assert!(out.contains("blur_frames = false"), "{out}");
    assert!(!load(&out).glass_blur_frames, "it reads back off");
}

#[test]
fn the_sample_takes_the_glass_transmission_and_lift_and_save_keeps_them() {
    let text = "[appearance]\ninterface = \"glass\"\n\n[glass]\ntransmission = [80, 90, 100]\ninactive_lift = 20\n";
    let mut want = load(text);
    let g = crate::appearancepage::glass(&want);
    assert_eq!((g.transmission, g.inactive_lift), ([80, 90, 100], 20));
    want.glass_intensity = 75;
    let out = saved(text, &want);
    assert!(out.contains("transmission = [80, 90, 100]\n"), "{out}");
    assert!(out.contains("inactive_lift = 20\n"), "{out}");
}

#[test]
fn save_refuses_a_file_that_does_not_parse() {
    let broken = "terminal = \"foot\"\n[metrics\nframe_width = 4\n";
    let mut s = load(broken);
    s.terminal = "kitty".into();

    let err =
        save(broken, &s, &Settings::default()).expect_err("a broken file is not ours to rewrite");
    assert!(!err.is_empty());
}

#[test]
fn wallpaper_water_round_trips() {
    for v in ["calm", "lively", "rain", "off"] {
        let mut s = load("");
        s.wallpaper_water = v.into();
        let out = saved("", &s);
        if v != "off" {
            assert!(out.contains(&format!("water = \"{v}\"")), "{out}");
        }
        assert_eq!(load(&out).wallpaper_water, v);
    }
    assert_eq!(load("").wallpaper_water, "off");
}

#[test]
fn glass_under_a_high_contrast_scheme_shows_no_wallpaper_unless_one_is_set() {
    let glass = "[appearance]\ninterface = \"glass\"\n";
    assert!(!load(glass).wallpaper.is_empty(), "Glass's own built-in");
    let scheme = format!("{glass}color_scheme = \"High Contrast Black\"\n");
    assert_eq!(load(&scheme).wallpaper, "", "the scheme's colour");
    let set = format!("{scheme}[wallpaper]\nimage = \"/w/a.jpg\"\n");
    assert_eq!(
        load(&set).wallpaper,
        "/w/a.jpg",
        "a picture that is set stays"
    );
}

#[test]
fn glass_wallpaper_picked_under_high_contrast_is_written_and_the_scheme_alone_writes_none() {
    let glass = "[appearance]\ninterface = \"glass\"\n";
    let built_in = load(glass).wallpaper;
    let scheme = format!("{glass}color_scheme = \"High Contrast Black\"\n");
    let set = format!("{scheme}[wallpaper]\nimage = \"/w/a.jpg\"\n");
    for text in [&scheme, &set] {
        let mut want = load(text);
        want.wallpaper = built_in.clone();
        assert_eq!(load(&saved(text, &want)), want, "{text}");
        let mut want = load(text);
        want.glass_style = "onyx".into();
        switch_style(&mut want, "glass", text);
        want.wallpaper = built_in.clone();
        assert_eq!(load(&saved(text, &want)), want, "with a new style: {text}");
    }

    let mut on = load(glass);
    on.color_scheme = "High Contrast Black".into();
    assert_eq!(saved(glass, &on), scheme, "the wallpaper gives way");
    let mut off = load(&scheme);
    off.color_scheme.clear();
    assert_eq!(saved(&scheme, &off), glass, "the wallpaper is back");
}

#[test]
fn an_interface_switch_picks_no_wallpaper_under_high_contrast() {
    let base = load("");
    let mut want = base.clone();
    want.interface = "glass".into();
    switch_interface(&mut want, "classic", "", &base);
    want.color_scheme = "High Contrast Black".into();
    let glass = save("", &want, &base).expect("parses");
    assert!(!glass.contains("image"), "{glass}");

    let base = load(&glass);
    let mut want = base.clone();
    for (from, to) in [("glass", "classic"), ("classic", "glass")] {
        want.interface = to.into();
        switch_interface(&mut want, from, &glass, &base);
    }
    assert_eq!(want, base, "there and back leaves nothing to apply");
}

#[test]
fn load_reads_the_keys_it_knows() {
    let s = load(SAMPLE);
    assert_eq!(s.terminal, "foot");
    assert_eq!(s.font_family, "Tahoma, DejaVu Sans");
    assert_eq!(s.font_size_px, 12);
    assert_eq!(s.lock_after, 0);
}

#[test]
fn load_falls_back_to_the_compositors_defaults() {
    let s = load("");
    assert_eq!(s, Settings::default());
    assert_eq!(s.terminal, "reprise-terminal");
    assert_eq!(s.taskbar_height, 28);
    assert_eq!(s.task_manager, "", "an absent key is the empty string");
}

#[test]
fn load_ignores_a_file_that_does_not_parse() {
    assert_eq!(load("terminal = "), Settings::default());
}

#[test]
fn save_leaves_an_unchanged_file_byte_identical() {
    let s = load(SAMPLE);
    assert_eq!(saved(SAMPLE, &s), SAMPLE);
}

#[test]
fn save_rewrites_only_the_key_that_changed() {
    let mut s = load(SAMPLE);
    s.terminal = "kitty".into();
    let out = saved(SAMPLE, &s);
    assert_eq!(out, SAMPLE.replace("\"foot\"", "\"kitty\""));
    assert!(
        out.contains("# what Super+Return runs"),
        "the trailing comment survives: {out}"
    );
}

#[test]
fn save_removes_a_key_that_is_back_to_its_default() {
    let mut s = load(SAMPLE);
    s.font_size_px = 11;
    let out = saved(SAMPLE, &s);
    assert!(!out.contains("size_px"), "{out}");
    assert!(out.contains("family = [\"Tahoma\", \"DejaVu Sans\"]"));
}

#[test]
fn save_creates_a_table_only_when_a_key_needs_one() {
    let mut s = load(SAMPLE);
    let untouched = saved(SAMPLE, &s);
    assert!(!untouched.contains("[power]"), "nothing needed it");

    s.poweroff = "loginctl poweroff".into();
    let out = saved(SAMPLE, &s);
    assert!(out.contains("[power]"));
    assert!(out.contains("poweroff = \"loginctl poweroff\""));
    assert!(!out.contains("standby"), "the defaults stay out: {out}");
}

#[test]
fn save_writes_the_font_family_back_as_an_array() {
    let mut s = load(SAMPLE);
    s.font_family = "Verdana, Tahoma".into();
    let out = saved(SAMPLE, &s);
    assert!(out.contains("family = [\"Verdana\", \"Tahoma\"]"), "{out}");
    assert_eq!(load(&out).font_family, "Verdana, Tahoma");
}

#[test]
fn save_starts_a_file_from_nothing() {
    let s = Settings {
        taskbar_height: 32,
        ..Settings::default()
    };
    let out = saved("", &s);
    assert_eq!(out, "[metrics]\ntaskbar_height = 32\n");
    assert_eq!(load(&out).taskbar_height, 32);
}

#[test]
fn mode_saves_dark_under_appearance_and_drops_light() {
    let base = Settings::default();
    let want = Settings {
        mode: "dark".into(),
        ..base.clone()
    };
    let text = save("", &want, &base).unwrap();
    assert_eq!(text, "[appearance]\nmode = \"dark\"\n");
    assert_eq!(load(&text).mode, "dark");
    let back = save(&text, &base, &want).unwrap();
    assert!(
        !back.contains("mode ="),
        "light, the default, drops the key: {back}"
    );
}

#[test]
fn glass_material_and_frame_save_their_names_and_drop_the_defaults() {
    let base = Settings::default();
    let want = Settings {
        glass_material: "smoked".into(),
        glass_frame: "square".into(),
        ..base.clone()
    };
    let text = save("", &want, &base).unwrap();
    assert_eq!(text, "[glass]\nmaterial = \"smoked\"\nframe = \"square\"\n");
    let back = load(&text);
    assert_eq!(
        (back.glass_material.as_str(), back.glass_frame.as_str()),
        ("smoked", "square")
    );
    assert_eq!(
        save(&text, &base, &want).unwrap(),
        "",
        "frosted and rounded, the defaults, drop both keys"
    );
}

#[test]
fn appearance_defaults_match_the_compositor() {
    let d = Settings::default();
    assert_eq!(
        (d.interface.as_str(), d.color_scheme.as_str()),
        ("classic", "")
    );
    let g = reprisekit::glass::Settings::default();
    assert_eq!(reprisekit::glass::swatch(&d.glass_color), Some(g.color));
    assert_eq!(d.glass_intensity, i64::from(g.intensity));
    assert_eq!(d.glass_orb_glow, i64::from(g.orb_glow));
    assert_eq!(
        (d.glass_transparency, d.glass_fast_drag, d.glass_blur_frames),
        (g.transparency, g.fast_drag, g.blur_frames)
    );
    assert_eq!(
        (d.glass_blur, d.glass_streaks),
        (i64::from(g.blur), g.streaks)
    );
    assert_eq!(reprisekit::glass::Mode::parse(&d.mode), Some(g.mode));
    assert_eq!(
        reprisekit::glass::Material::parse(&d.glass_material),
        Some(g.material)
    );
    assert_eq!(
        reprisekit::glass::NotifyStyle::parse(&d.glass_notification_style),
        Some(g.notification)
    );
    assert_eq!(
        reprisekit::glass::Frame::parse(&d.glass_frame),
        Some(g.frame)
    );
    assert_eq!(d.glass_custom, "");
    assert_eq!((d.wallpaper.as_str(), d.background.as_str()), ("", ""));
    assert_eq!(
        reprisekit::wallpaper::Position::parse(&d.wallpaper_position),
        Some(reprisekit::wallpaper::Position::default())
    );
    assert_eq!(
        d.system_icons,
        ["documents", "computer", "home", "recycle-bin"]
    );
}

#[test]
fn a_glass_colour_no_swatch_names_is_the_custom_one() {
    assert_eq!(
        load("[glass]\ncolor = \"#102030\"\n").glass_custom,
        "#102030"
    );
    assert_eq!(load("[glass]\ncolor = \"ruby\"\n").glass_custom, "");
    // Sky's own colour spelled out is Sky, not a custom colour.
    assert_eq!(load("[glass]\ncolor = \"#70AFFC\"\n").glass_custom, "");
    assert_eq!(glass_swatch("#70AFFC"), Some("sky"));
    assert_eq!(glass_swatch("leaf"), Some("leaf"));
    assert_eq!(glass_swatch("#102030"), None);
}

#[test]
fn system_icons_keep_their_order_and_the_bin() {
    let have: Vec<String> = vec!["computer".into(), "recycle-bin".into()];
    assert_eq!(
        system_icons_with(&have, "documents", true),
        ["computer", "recycle-bin", "documents"]
    );
    assert_eq!(system_icons_with(&have, "computer", false), ["recycle-bin"]);
    assert_eq!(system_icons_with(&have, "computer", true), have);
    // A list without the bin gets it back at the end; a name the
    // desktop does not know stays where it was.
    let odd: Vec<String> = vec!["home".into(), "nowhere".into()];
    assert_eq!(
        system_icons_with(&odd, "computer", true),
        ["home", "nowhere", "computer", "recycle-bin"]
    );
}

#[test]
fn a_hand_ordered_icon_list_keeps_its_order() {
    let hand: Vec<String> = ["computer", "recycle-bin", "documents", "custom-x"]
        .map(String::from)
        .to_vec();
    let off = system_icons_with(&hand, "computer", false);
    assert_eq!(off, ["recycle-bin", "documents", "custom-x"]);
    assert_eq!(
        system_icons_with(&off, "computer", true),
        ["recycle-bin", "documents", "custom-x", "computer"]
    );
    let off = system_icons_with(&hand, "documents", false);
    assert_eq!(
        system_icons_with(&off, "documents", true),
        ["computer", "recycle-bin", "custom-x", "documents"]
    );
}

#[test]
fn older_icon_names_load_as_the_current_ones() {
    let s = load("system_icons = [\"my-computer\", \"my-network-places\", \"recycle-bin\"]\n");
    assert_eq!(s.system_icons, ["computer", "recycle-bin"]);
}

#[test]
fn the_start_menu_style_defaults_follow_the_interface() {
    assert_eq!(Settings::for_interface("glass").startmenu_style, "glass");
    assert_eq!(
        Settings::for_interface("classic").startmenu_style,
        "classic"
    );
    assert_eq!(Settings::for_interface("blue").startmenu_style, "blue");
}

#[test]
fn a_new_interface_resets_the_scheme_and_the_unset_defaults() {
    let text = "[appearance]\ncolor_scheme = \"Brick\"\n[taskbar]\npinned = false\n";
    let loaded = load(text);
    let mut s = loaded.clone();
    s.background = "#102030".into();
    s.interface = "glass".into();
    switch_interface(&mut s, "classic", text, &loaded);
    assert_eq!(s.color_scheme, "", "the scheme goes back to Glass's own");
    assert_eq!(s.background, "#102030", "the desktop colour is its own key");
    assert_eq!(s.taskbar_buttons, "combine", "unset: Glass's default");
    assert!(s.taskbar_peek && s.window_animation && s.hover_fade && s.taskbar_slide);
    assert!(!s.taskbar_pinned, "the file sets it");
    s.interface = "classic".into();
    switch_interface(&mut s, "glass", text, &loaded);
    assert_eq!(s.taskbar_buttons, "when_full");
    assert!(!s.taskbar_peek && !s.window_animation && !s.hover_fade && !s.taskbar_slide);
}

#[test]
fn picking_the_interface_back_keeps_the_colour_scheme() {
    let text = "[appearance]\ninterface = \"blue\"\ncolor_scheme = \"Olive Green\"\n\
                [glass]\ncolor = \"ruby\"\n";
    let loaded = load(text);
    let mut want = loaded.clone();
    want.interface = "classic".into();
    switch_interface(&mut want, "blue", text, &loaded);
    assert_eq!(want.color_scheme, "", "Classic's own scheme");
    want.interface = "blue".into();
    switch_interface(&mut want, "classic", text, &loaded);
    assert_eq!(want.color_scheme, "Olive Green");
    assert_eq!(want.glass_color, "ruby");
    assert_eq!(want, loaded, "OK has nothing to write");
    assert_eq!(save(text, &want, &loaded).expect("parses"), text);
}

#[test]
fn a_new_interface_and_its_own_wallpaper_save_over_the_files_in_one_apply() {
    let image = "[wallpaper]\nimage = \"/w/a.jpg\"\n";
    let glass = format!("[appearance]\ninterface = \"glass\"\n{image}");
    for (text, from, to) in [(image, "classic", "glass"), (&glass, "glass", "classic")] {
        let base = load(text);
        let mut want = base.clone();
        want.interface = to.into();
        switch_interface(&mut want, from, text, &base);
        assert_eq!(want.wallpaper, "/w/a.jpg", "the file sets it");
        assert!(saved(text, &want).contains("/w/a.jpg"), "unless picked");
        want.wallpaper = Settings::for_look(to, "glass").wallpaper;
        let out = saved(text, &want);
        assert!(!out.contains("image"), "{out}");
        assert_eq!(load(&out), want);
    }
}

#[test]
fn a_switched_interface_is_written_against_its_own_defaults() {
    let base = load("");
    let mut want = base.clone();
    want.interface = "glass".into();
    switch_interface(&mut want, "classic", "", &base);
    let out = save("", &want, &base).expect("parses");
    assert_eq!(
        out, "[appearance]\ninterface = \"glass\"\n",
        "no Glass default is pinned"
    );
    assert_eq!(load(&out), want);
    let base = want.clone();
    want.interface = "classic".into();
    switch_interface(&mut want, "glass", &out, &base);
    let out = save(&out, &want, &base).expect("parses");
    assert_eq!(
        out, "",
        "Classic is the default, so the key and its table go"
    );
}

#[test]
fn switcher_defaults_follow_the_interface() {
    let g = Settings::for_interface("glass");
    assert_eq!(g.switcher_style, "thumbnails");
    assert!(g.switcher_desktop && g.switcher_peek && g.switcher_preview && g.switcher_flip);
    let c = Settings::for_interface("classic");
    assert_eq!(c.switcher_style, "icons");
    assert!(!c.switcher_desktop && !c.switcher_peek && c.switcher_preview && !c.switcher_flip);
}

#[test]
fn window_shake_follows_the_interface_and_auto_reads_as_its_default() {
    assert!(Settings::for_interface("glass").window_shake);
    assert!(!Settings::for_interface("classic").window_shake);
    assert!(!Settings::for_interface("blue").window_shake);
    let glass = "[appearance]\ninterface = \"glass\"\n";
    assert!(load(&format!("{glass}[windows]\nshake = \"auto\"\n")).window_shake);
    assert!(!load(&format!("{glass}[windows]\nshake = false\n")).window_shake);
    let base = load(glass);
    let off = Settings {
        window_shake: false,
        ..base.clone()
    };
    let text = save(glass, &off, &base).unwrap();
    assert!(text.contains("shake = false"), "{text}");
    assert!(!save(&text, &base, &off).unwrap().contains("shake"));
}

#[test]
fn a_dark_schedule_loads_as_its_mode_and_picking_light_or_dark_ends_it() {
    let night = load("[appearance]\ninterface = \"glass\"\nmode = \"night\"\n");
    assert_eq!(night.mode, "night");
    let text = "[appearance]\nmode = \"hours\"\ndark_from = \"22:00\"\n";
    let base = load(text);
    assert_eq!(
        (
            base.mode.as_str(),
            base.dark_from.as_str(),
            base.dark_to.as_str()
        ),
        ("hours", "22:00", "07:00")
    );
    let dark = Settings {
        mode: "dark".into(),
        ..base.clone()
    };
    let saved = save(text, &dark, &base).unwrap();
    let c = repriseconf::config::Config::parse(&saved).unwrap();
    assert!(
        c.dark && !c.mode.mode.scheduled(),
        "no schedule left: {saved}"
    );
}

#[test]
fn the_glass_mode_keys_load_and_a_mode_change_moves_them_to_appearance() {
    let text = "[appearance]\ninterface = \"glass\"\n\n[glass]\nmode = \"hours\"\ndark_from = \"22:00\"\nintensity = 50\n";
    let base = load(text);
    assert_eq!(
        (base.mode.as_str(), base.dark_from.as_str()),
        ("hours", "22:00")
    );
    let night = Settings {
        mode: "night".into(),
        ..base.clone()
    };
    let saved = save(text, &night, &base).unwrap();
    assert_eq!(
        saved,
        "[appearance]\ninterface = \"glass\"\nmode = \"night\"\ndark_from = \"22:00\"\n\n[glass]\nintensity = 50\n"
    );
    let c = repriseconf::config::Config::parse(&saved).unwrap();
    assert!(c.moved.is_empty(), "{saved}");
    assert_eq!(c.mode.from, 22 * 60, "the unmoved time goes along");
    let other = Settings {
        glass_intensity: 60,
        ..base.clone()
    };
    assert!(
        save(text, &other, &base)
            .unwrap()
            .contains("mode = \"hours\""),
        "another change leaves the old keys where they are"
    );
    assert_eq!(
        load("[glass]\nmode = \"dark\"\n").mode,
        "light",
        "Classic ignores Glass's keys"
    );
}

#[test]
fn leaving_glass_moves_its_mode_keys_so_the_sheets_mode_stays() {
    let text = "[appearance]\ninterface = \"glass\"\n\n[glass]\nmode = \"dark\"\n";
    let base = load(text);
    assert_eq!(base.mode, "dark");
    let classic = Settings {
        interface: "classic".into(),
        ..base.clone()
    };
    let saved = save(text, &classic, &base).unwrap();
    let c = repriseconf::config::Config::parse(&saved).unwrap();
    assert!(
        c.dark && c.interface == reprisekit::interface::Interface::Classic,
        "{saved}"
    );
    assert_eq!(load(&saved).mode, "dark");
}

#[test]
fn entering_glass_drops_the_inert_glass_mode_keys() {
    let text = "[appearance]\nmode = \"dark\"\n\n[glass]\nmode = \"dark\"\n";
    let base = load(text);
    let light_glass = Settings {
        interface: "glass".into(),
        mode: "light".into(),
        ..base.clone()
    };
    let saved = save(text, &light_glass, &base).unwrap();
    let c = repriseconf::config::Config::parse(&saved).unwrap();
    assert!(
        !c.dark && c.interface == reprisekit::interface::Interface::Glass,
        "{saved}"
    );
    assert!(!saved.contains("[glass]"), "{saved}");
}

#[test]
fn save_round_trips_every_field() {
    let s = Settings {
        terminal: "kitty".into(),
        script_terminal: "close".into(),
        script_open: "terminal".into(),
        confirm_scripts: false,
        task_manager: "htop".into(),
        startmenu_banner: "Reprise".into(),
        startmenu_style: "glass".into(),
        startmenu_places: vec!["run".into(), "documents".into()],
        startmenu_power: "restart".into(),
        startmenu_programs: 4,
        desktop_icons: false,
        hide_extensions: true,
        start_icon: false,
        switcher_preview: false,
        switcher_desktop: true,
        switcher_peek: true,
        switcher_flip: true,
        preview_taskbar: false,
        osd_caps_lock: false,
        osd_num_lock: false,
        osd_layout: false,
        auto_rotate: false,
        previews_fps: 30,
        switcher_style: "thumbnails".into(),
        switcher_size: "medium".into(),
        hot_corner: "top-right".into(),
        screenshot_save: false,
        screenshot_record_sound: true,
        screenshot_record_microphone: true,
        screenshot_format: "jxl".into(),
        screenshot_png_compression: "best".into(),
        screenshot_jpg_quality: 75,
        screenshot_jxl_lossless: false,
        screenshot_jxl_quality: 80,
        screenshot_jxl_effort: 3,
        screenshot_delay: 5,
        screenshot_screen: "pointer".into(),
        recording_codec: "av1".into(),
        recording_encoder: "vaapi".into(),
        recording_rate: "constant".into(),
        recording_quality: 70,
        recording_bitrate: 3000,
        recording_frame_rate: 30,
        recording_keyframe_interval: 2,
        recording_audio_codec: "opus".into(),
        recording_audio_bitrate: 96,
        recording_audio_vbr: false,
        recording_flac_compression: 8,
        clipboard_history: false,
        clipboard_trusted: vec!["org.example.Pass".into()],
        clipboard_terminal_apps: vec!["st".into()],
        focus_prompts: vec!["/usr/libexec/ask-pass".into()],
        interface: "blue".into(),
        color_scheme: "Olive Green".into(),
        glass_color: "#102030".into(),
        mode: "dark".into(),
        dark_from: "20:30".into(),
        dark_to: "05:45".into(),
        dark_color_scheme: "Nord".into(),
        glass_material: "smoked".into(),
        glass_frame: "square".into(),
        glass_style: "onyx".into(),
        glass_notification_style: "lozenge".into(),
        glass_custom: "#102030".into(),
        glass_intensity: 70,
        glass_transparency: false,
        glass_blur: 4,
        glass_streaks: false,
        glass_fast_drag: false,
        glass_blur_frames: false,
        glass_opaque_max: false,
        glass_orb_glow: 35,
        glass_transmission: reprisekit::glass::TRANSMISSION,
        glass_inactive_lift: reprisekit::glass::INACTIVE_LIFT,
        wallpaper: "/usr/share/backgrounds/a.png".into(),
        wallpaper_position: "tile".into(),
        wallpaper_water: "rain".into(),
        drive_insert: "open".into(),
        wallpaper_desktops: vec!["".into(), "reprise:tarn/dusk".into()],
        output_wallpapers: vec![
            crate::model::OutputWallpaper {
                name: "DP-1".into(),
                wallpaper: "reprise:fold/sand".into(),
                position: String::new(),
            },
            crate::model::OutputWallpaper {
                name: "Virtual-2".into(),
                wallpaper: "~/w/b.png".into(),
                position: "center".into(),
            },
        ],
        slideshow: "~/Pictures/Slides".into(),
        slideshow_interval: 5,
        slideshow_shuffle: true,
        saver: "photos".into(),
        saver_speed: 8,
        saver_stars: 400,
        saver_shapes: 3,
        saver_cycle: false,
        saver_folder: "/srv/photos".into(),
        saver_photo_seconds: 20,
        background: "#336699".into(),
        colors: Vec::new(),
        system_icons: vec!["computer".into(), "recycle-bin".into()],
        desktop_widgets: vec!["meter".into(), "clock".into()],
        taskbar_buttons: "never".into(),
        taskbar_pinned: true,
        taskbar_small_icons: true,
        taskbar_show_desktop: true,
        taskbar_peek: true,
        taskbar_tray_overflow: true,
        taskbar_badges: false,
        taskbar_per_monitor: true,
        taskbar_all_displays: false,
        taskbar_network_meter: true,
        taskbar_calendar_events: false,
        notification_sound: false,
        notify_no_balloons: vec!["discord".into()],
        notify_no_sounds: vec!["org.mozilla.Thunderbird".into(), "mail".into()],
        quiet_hours: vec!["23:00".into(), "06:30".into()],
        auto_dnd: false,
        sound_theme: "ocean".into(),
        bell: false,
        sound_events: false,
        allow_boost: true,
        taskbar_position: "top".into(),
        taskbar_side_width: 140,
        taskbar_auto_hide: true,
        taskbar_reveal_on_edge: false,
        taskbar_reveal_on_keys: false,
        taskbar_reveal_on_attention: false,
        taskbar_attention_flash: 0,
        recent_files: false,
        location: false,
        capture_border: false,
        debug_overlay: true,
        debug_overlay_in_captures: true,
        launcher_files: false,
        launcher_contents: true,
        launcher_windows: false,
        launcher_providers: vec![
            "org.gnome.Nautilus.desktop".into(),
            "org.gnome.Calculator.desktop".into(),
        ],
        launcher_providers_off: vec!["org.gnome.Calculator.desktop".into()],
        thumbnail_cache: false,
        thumbnail_max_mb: 64,
        external_thumbnailers: false,
        low_space_percent: 0,
        remote_port: 3390,
        remote_quality: "sharp".into(),
        remote_frame_rate: 30,
        remote_encoder: "software".into(),
        remote_sound: false,
        remote_lock_on_leave: false,
        remote_lock_grace_s: 30,
        remote_capture_border: true,
        remote_laptop_screen: "show".into(),
        remote_second_client: "replace".into(),
        desktops: 1,
        desktop_animation: "slide-vertical".into(),
        desktop_animation_ms: 350,
        pager_mark: "tile".into(),
        wheel_on_desktop: true,
        desktop_names: vec!["Work".into(), "".into(), "Chat".into()],
        remember_windows: false,
        window_tabs: false,
        window_shake: true,
        title_double_click: "shade".into(),
        session_restore: true,
        session_exclude: vec!["steam*".into()],
        session_end_processes: false,
        restart_notice: false,
        shm_gpu_copy: true,
        xwayland_native_scale: true,
        display_gpu: None,
        font_family: "Verdana".into(),
        font_size_px: 13,
        font_antialias: true,
        font_subpixel: "rgb".into(),
        font_contrast: "strong".into(),
        font_shell_dlg: "/opt/fonts/dlg.ttf".into(),
        icon_theme: "hicolor".into(),
        gtk_theme: "Arc-Dark".into(),
        qt_platform_theme: "qt6ct".into(),
        font_smoothing: "subpixel".into(),
        gtk4_colors: true,
        cursor_theme: "Adwaita".into(),
        cursor_size: 48,
        frame_width: 5,
        caption_height: 20,
        taskbar_height: 32,
        menu_shadow: 0,
        menu_hover_ms: 300,
        menu_fade_ms: 0,
        menu_animation: "slide".into(),
        window_animation: true,
        window_open_ms: 300,
        window_close_ms: 180,
        hover_fade: true,
        hover_in_ms: 90,
        hover_out_ms: 400,
        taskbar_slide: true,
        session_fade: false,
        logon_animation: false,
        peek_fade: false,
        tooltip_fade: false,
        preview_fade: false,
        switcher_fade: false,
        switcher_glide: false,
        minimize_animation: false,
        task_button_slide: false,
        reduce_motion: true,
        double_click_ms: 400,
        kb_layout: "hu".into(),
        kb_variant: "nodeadkeys".into(),
        kb_model: "pc105".into(),
        kb_options: "ctrl:nocaps".into(),
        repeat_rate: 30,
        repeat_delay: 500,
        layout_per_window: true,
        shortcut_overlay: false,
        shortcut_overlay_ms: 600,
        standby: "loginctl suspend".into(),
        poweroff: "loginctl poweroff".into(),
        reboot: "loginctl reboot".into(),
        hibernate: "loginctl hibernate".into(),
        lock_on_sleep: false,
        // Read only: save never writes it.
        power_locker: String::new(),
        lock_after: 300,
        blank_after: 120,
        lock_fade: 4,
        away_device: "AA:BB:CC:DD:EE:01".into(),
        away_after_s: 45,
        lock_media: "controls".into(),
        mouse_speed: -5,
        mouse_accel: false,
        mouse_natural: true,
        touchpad_speed: 10,
        touchpad_accel: false,
        touchpad_natural: true,
        touchpad_left_handed: true,
        mouse_scroll_speed: 25,
        mouse_middle: true,
        mouse_left_handed: true,
        touchpad_scroll_speed: 5,
        touchpad_enabled: false,
        disable_with_mouse: true,
        click_method: "clickfinger".into(),
        tap_to_click: false,
        two_finger_scroll: false,
        two_finger_tap_right_click: false,
        disable_while_typing: false,
        gestures_enabled: false,
        gesture_fingers: 4,
        snap_enabled: false,
        snap_picker: false,
        snap_bar: false,
        snap_layouts: "1|1 2-1:2".into(),
        snap_distance: 15,
        dim_inactive: 25,
        hidden_frame_rate: 10,
        nl_enabled: true,
        nl_temperature: 3400,
        nl_schedule: "fixed".into(),
        nl_from: "20:30".into(),
        nl_to: "06:00".into(),
        sticky_keys: true,
        sticky_lock: false,
        sticky_two_keys_off: false,
        slow_keys: true,
        slow_keys_delay: 3,
        bounce_keys: true,
        bounce_keys_delay: 12,
        key_shortcuts: false,
        high_contrast_shortcut: false,
        color_filter: "protanopia".into(),
        color_filter_intensity: 60,
        magnifier_follow: "pointer".into(),
        mouse_keys: true,
        mouse_keys_num_lock: false,
        mouse_keys_speed: 900,
        mouse_keys_acceleration: 25,
        text_size: 150,
        visual_bell: "window".into(),
        locate_pointer: true,
        shortcuts: (default_shortcuts().into_iter())
            .map(|b| match b.keys.as_str() {
                "Super+t" => Shortcut::new("Super+t", "spawn", "foot"),
                _ => b,
            })
            .collect(),
        // The portal adds these; the sheet only edits what is there.
        programs: Vec::new(),
        denied: Vec::new(),
        startmenu: vec![crate::startmenu::Entry::item(
            "&Web",
            "web-browser",
            crate::startmenu::Target::Command("firefox".into()),
        )],
        tablet_pads: vec![crate::tabletpage::PadEntry {
            name: "Wacom*".into(),
            buttons: [(1, "zoom-in".to_string())].into(),
            ring_up: "ctrl+plus".into(),
            ..Default::default()
        }],
        window_rules: vec![crate::windowrules::Rule {
            app_id: "foot".into(),
            desktop: Some(2),
            ..Default::default()
        }],
    };
    let out = saved(SAMPLE, &s);
    assert_eq!(load(&out), s);
}

#[test]
fn snap_layouts_write_as_an_array_and_read_back() {
    let want = Settings {
        snap_picker: false,
        snap_layouts: "1|1,2|1  1:2|1:2".into(),
        ..Settings::default()
    };
    let out = saved("", &want);
    assert!(
        out.contains(r#"layouts = ["1|1", "2|1", "1:2|1:2"]"#),
        "{out}"
    );
    assert!(out.contains("picker = false"), "{out}");
    let got = load(&out);
    assert!(!got.snap_picker);
    assert_eq!(got.snap_layouts, "1|1 2|1 1:2|1:2");
    let cleared = Settings {
        snap_layouts: String::new(),
        ..got.clone()
    };
    let out = save(&out, &cleared, &got).unwrap();
    assert!(!out.contains("layouts"), "empty is the default: {out}");
}

#[test]
fn validate_refuses_a_snap_layout_the_compositor_would() {
    let base = Settings::default();
    let with = |l: &str| Settings {
        snap_layouts: l.into(),
        ..Settings::default()
    };
    assert_eq!(validate(&with("1|1 2-1:2"), &base), Ok(()));
    assert_eq!(
        validate(&with("1|1 1|0"), &base),
        Err(r#"Layout 2 (1|0): "0" is not a size. A band's size is a number above 0."#.into())
    );
    assert_eq!(
        validate(&with("1|1-1"), &base),
        Err("Layout 1 (1|1-1) mixes | and -: a layout splits into columns with | or into rows with -.".into())
    );
    assert_eq!(
        validate(&with("1 2 1:9"), &base),
        Err(
            r#"Layout 3 (1:9): "9" is not a number of parts. A band splits into 1 to 6 parts."#
                .into()
        )
    );
    assert_eq!(
        validate(&with("1|1|1|1|1|1|1"), &base),
        Err("Layout 1 (1|1|1|1|1|1|1) has more than 6 bands.".into())
    );
    assert_eq!(
        validate(&with("1 1 1 1 1 1 1"), &base),
        Err("Snap layouts: at most 6 layouts, got 7.".into())
    );
}

#[test]
fn shortcuts_default_to_the_compositors_list() {
    let s = load("");
    assert_eq!(s.shortcuts.len(), 71);
    assert_eq!(
        s.shortcuts[0],
        Shortcut::new("Super+Return", "terminal", "")
    );
    assert_eq!(
        s.shortcuts[10],
        Shortcut::new("Super+Shift+b", "toggleframe", "")
    );
    assert_eq!(
        s.shortcuts[11],
        Shortcut::new("Super+space", "launcher", "")
    );
    assert_eq!(s.shortcuts[14], Shortcut::new("Super+c", "center", ""));
    assert_eq!(
        s.shortcuts[18],
        Shortcut::new("Super+Down", "snap-down", "")
    );
    assert_eq!(
        s.shortcuts[26],
        Shortcut::new("Super+Ctrl+WheelDown", "desktop-next", "")
    );
    assert_eq!(
        s.shortcuts[28],
        Shortcut::new("Super+Ctrl+Shift+Right", "desktop-carry-next", "")
    );
    assert_eq!(
        s.shortcuts[30],
        Shortcut::new("Alt+Sys_Req", "screenshot-window", "")
    );
    assert_eq!(validate(&s, &Settings::default()), Ok(()));
}

#[test]
fn every_compositor_action_bound_in_the_file_lets_apply_through() {
    for (id, _) in repriseconf::keybind::ACTION_NAMES {
        let s = load(&format!(
            "[[keybinds]]\nkeys = \"Super+F9\"\naction = \"{id}\"\n"
        ));
        assert!(s.shortcuts.iter().any(|sc| sc.action == *id), "{id} loads");
        assert_eq!(validate(&s, &s), Ok(()), "{id}");
    }
}

#[test]
fn a_keybinds_table_in_the_file_layers_over_the_defaults() {
    let text = "[[keybinds]]\nkeys = \"Super+t\"\naction = \"spawn\"\ncommand = \"foot\"\n\n\
                [[keybinds]]\nkeys = \"Super+q\"\naction = \"none\"\n\n\
                [[keybinds]]\nkeys = \"Super+F9\"\naction = \"lock\"\n";
    let s = load(text);
    let mut want = default_shortcuts();
    let t = want.iter().position(|b| b.keys == "Super+t").unwrap();
    want[t] = Shortcut::new("Super+t", "spawn", "foot");
    let q = want.iter().position(|b| b.keys == "Super+q").unwrap();
    want[q] = Shortcut::new("Super+q", "none", "");
    want.push(Shortcut::new("Super+F9", "lock", ""));
    assert_eq!(s.shortcuts, want);
}

#[test]
fn an_old_screen_order_action_reads_as_its_direction() {
    let text = "[[keybinds]]\nkeys = \"Super+F9\"\naction = \"move-output-prev\"\n";
    let s = load(text);
    assert!(
        (s.shortcuts).contains(&Shortcut::new("Super+F9", "move-output-left", "")),
        "{:?}",
        s.shortcuts
    );
}

#[test]
fn a_none_row_stays_only_on_a_free_default_chord() {
    let text = "[[keybinds]]\nkeys = \"Super+F9\"\naction = \"none\"\n\n\
                [[keybinds]]\nkeys = \"Super+w\"\naction = \"none\"\n\n\
                [[keybinds]]\nkeys = \"Super+w\"\naction = \"lock\"\n";
    let s = load(text);
    assert!(
        !s.shortcuts.iter().any(|b| b.action == "none"),
        "{:?}",
        s.shortcuts
    );
    assert!(s.shortcuts.contains(&Shortcut::new("Super+w", "lock", "")));
}

#[test]
fn remove_on_a_default_sets_it_to_none_and_an_action_brings_it_back() {
    let mut s = load(SAMPLE);
    let q = s
        .shortcuts
        .iter()
        .position(|b| b.keys == "Super+q")
        .unwrap();
    s.shortcuts.push(Shortcut::new("Super+F9", "lock", ""));
    let mut removed = s.clone();
    forget(&mut removed, Row::Bind(q));
    let last = removed.shortcuts.len() - 1;
    forget(&mut removed, Row::Bind(last));
    assert_eq!(removed.shortcuts[q], Shortcut::new("Super+q", "none", ""));
    assert_eq!(removed.shortcuts.len(), s.shortcuts.len() - 1);
    assert_eq!(validate(&removed, &s), Ok(()));
    let out = save(SAMPLE, &removed, &load(SAMPLE)).unwrap();
    assert_eq!(
        out[SAMPLE.len()..].trim(),
        "[[keybinds]]\nkeys = \"Super+q\"\naction = \"none\"",
    );
    assert_eq!(load(&out), removed);

    let mut back = removed.clone();
    back.shortcuts[q] = Shortcut::new("Super+q", "close", "");
    let out = save(&out, &back, &removed).unwrap();
    assert!(!out.contains("keybinds"), "{out}");
    assert_eq!(load(&out).shortcuts, default_shortcuts());
}

#[test]
fn validate_takes_none_only_on_a_default_chord() {
    let mut s = Settings::default();
    s.shortcuts[0].action = "none".into();
    assert_eq!(validate(&s, &Settings::default()), Ok(()));
    s.shortcuts.push(Shortcut::new("Super+F9", "none", ""));
    assert!(validate(&s, &Settings::default()).is_err());
}

#[test]
fn shortcuts_save_what_differs_from_the_defaults_and_go_when_back_to_default() {
    let mut s = load(SAMPLE);
    s.shortcuts.push(Shortcut::new("Super+F9", "spawn", "foot"));
    let out = saved(SAMPLE, &s);
    assert!(
        out.starts_with(SAMPLE),
        "the rest of the file is untouched: {out}"
    );
    assert_eq!(
        out[SAMPLE.len()..].trim(),
        "[[keybinds]]\nkeys = \"Super+F9\"\naction = \"spawn\"\ncommand = \"foot\"",
        "no default is copied into the file"
    );
    assert_eq!(load(&out), s);

    let mut removed = s.clone();
    let q = removed
        .shortcuts
        .iter()
        .position(|b| b.keys == "Super+q")
        .unwrap();
    removed.shortcuts[q] = Shortcut::new("Super+q", "none", "");
    removed.shortcuts[2] = Shortcut::new("Alt+Tab", "flip", "");
    let out = save(&out, &removed, &s).unwrap();
    assert!(
        out.contains("[[keybinds]]\nkeys = \"Super+q\"\naction = \"none\"\n"),
        "a default set to none is written as none: {out}"
    );
    assert!(out.contains("[[keybinds]]\nkeys = \"Alt+Tab\"\naction = \"flip\"\n"));
    let mut reread = removed.clone();
    reread
        .shortcuts
        .insert(2, Shortcut::new("Alt+F4", "none", ""));
    assert_eq!(
        load(&out),
        reread,
        "a default moved off its chord reads back as none"
    );

    let out = save(&out, &load(SAMPLE), &removed).unwrap();
    assert!(!out.contains("keybinds"), "{out}");
}

#[test]
fn a_files_none_survives_a_rewrite_of_its_keybinds() {
    let text = "[[keybinds]]\nkeys = \"Super+l\"\naction = \"none\"\n";
    let base = load(text);
    let mut want = base.clone();
    want.shortcuts.push(Shortcut::new("Super+F9", "lock", ""));
    let out = save(text, &want, &base).unwrap();
    assert!(
        out.contains("[[keybinds]]\nkeys = \"Super+l\"\naction = \"none\"\n"),
        "{out}"
    );
    let l = (base.shortcuts.iter())
        .position(|b| b.keys == "Super+l")
        .unwrap();
    let back = load(&out);
    assert_eq!(back.shortcuts.len(), base.shortcuts.len(), "{back:?}");
    assert_eq!(
        back.shortcuts[l].keys, "Super+F9",
        "the lock bind reads as Super+l's moved"
    );
}

#[test]
fn a_default_given_new_keys_reads_back_in_its_own_row() {
    let text = "[[keybinds]]\nkeys = \"Super+e\"\naction = \"none\"\n\n\
                [[keybinds]]\nkeys = \"Super+F9\"\naction = \"lock\"\n\n\
                [[keybinds]]\nkeys = \"Super+f\"\naction = \"explorer\"\n";
    let s = load(text);
    let mut want = default_shortcuts();
    let e = want.iter().position(|b| b.keys == "Super+e").unwrap();
    want[e] = Shortcut {
        stands_for: Some("Super+e"),
        ..Shortcut::new("Super+f", "explorer", "")
    };
    want.push(Shortcut::new("Super+F9", "lock", ""));
    assert_eq!(s.shortcuts, want);
}

#[test]
fn a_none_default_takes_the_place_of_a_bind_only_when_as_many_binds_hold_its_action() {
    let text = "[[keybinds]]\nkeys = \"Super+l\"\naction = \"none\"\n\n\
                [[keybinds]]\nkeys = \"Super+F9\"\naction = \"lock\"\n\n\
                [[keybinds]]\nkeys = \"Super+F10\"\naction = \"lock\"\n";
    let s = load(text);
    let mut want = default_shortcuts();
    let l = want.iter().position(|b| b.keys == "Super+l").unwrap();
    want[l] = Shortcut::new("Super+l", "none", "");
    want.push(Shortcut::new("Super+F9", "lock", ""));
    want.push(Shortcut::new("Super+F10", "lock", ""));
    assert_eq!(s.shortcuts, want);
}

#[test]
fn a_default_sharing_its_action_with_another_default_reads_the_same_after_a_move() {
    let base = load("");
    let q = (base.shortcuts.iter())
        .position(|b| b.keys == "Super+q")
        .unwrap();
    let mut moved = base.clone();
    replace(&mut moved, q, Shortcut::new("Super+F12", "close", ""));
    assert_eq!(moved.shortcuts[q].stands_for, Some("Super+q"));
    assert_eq!(load(&saved("", &moved)).shortcuts, moved.shortcuts);
}

#[test]
fn both_defaults_of_an_action_moved_read_the_same_after_a_save() {
    let base = load("");
    let at = |keys: &str| {
        (base.shortcuts.iter())
            .position(|b| b.keys == keys)
            .unwrap()
    };
    let (q, f4) = (at("Super+q"), at("Alt+F4"));
    let mut moved = base.clone();
    replace(&mut moved, q, Shortcut::new("Super+F12", "close", ""));
    replace(&mut moved, f4, Shortcut::new("Super+F11", "close", ""));
    assert_eq!(moved.shortcuts[q].stands_for, Some("Super+q"));
    assert_eq!(moved.shortcuts[f4].stands_for, Some("Alt+F4"));
    assert_eq!(load(&saved("", &moved)).shortcuts, moved.shortcuts);
}

#[test]
fn a_default_moved_beside_another_bind_of_its_action_stands_for_nothing() {
    let mut s = load("");
    let l = (s.shortcuts.iter())
        .position(|b| b.keys == "Super+l")
        .unwrap();
    s.shortcuts.push(Shortcut::new("Super+F10", "lock", ""));
    replace(&mut s, l, Shortcut::new("Super+F9", "lock", ""));
    assert_eq!(s.shortcuts[l].stands_for, None);
    let back = load(&saved("", &s));
    assert!(
        back.shortcuts.iter().all(|b| b.stands_for.is_none()),
        "{back:?}"
    );
    assert_eq!(back.shortcuts[l], Shortcut::new("Super+l", "none", ""));
}

#[test]
fn a_default_moved_onto_another_defaults_chord_reads_the_same_after_a_save() {
    let base = load("");
    let e = (base.shortcuts.iter())
        .position(|b| b.keys == "Super+e")
        .unwrap();
    let explorer = |s: &Settings| {
        (s.shortcuts.iter())
            .filter(|b| b.action == "explorer")
            .map(|b| (b.keys.clone(), b.stands_for))
            .collect::<Vec<_>>()
    };
    let mut onto = base.clone();
    replace(&mut onto, e, Shortcut::new("Super+d", "explorer", ""));
    assert_eq!(explorer(&onto), [("Super+d".to_string(), None)]);
    assert_eq!(explorer(&load(&saved("", &onto))), explorer(&onto));
    let mut off = base.clone();
    replace(&mut off, e, Shortcut::new("Super+F9", "explorer", ""));
    assert_eq!(explorer(&off), [("Super+F9".to_string(), Some("Super+e"))]);
    assert_eq!(explorer(&load(&saved("", &off))), explorer(&off));
}

#[test]
fn validate_refuses_a_shortcut_it_cannot_bind() {
    let mut s = Settings::default();
    s.shortcuts.push(Shortcut::new("Hyper+x", "close", ""));
    assert!(validate(&s, &Settings::default()).is_err());
    s.shortcuts.pop();
    s.shortcuts.push(Shortcut::new("Super+", "close", ""));
    assert!(validate(&s, &Settings::default()).is_err());
    s.shortcuts.pop();
    s.shortcuts.push(Shortcut::new("Super+t", "spawn", ""));
    assert!(validate(&s, &Settings::default()).is_err());
    s.shortcuts.pop();
    s.shortcuts.push(Shortcut::new("Super+t", "nosuch", ""));
    assert!(validate(&s, &Settings::default()).is_err());
}

#[test]
fn workspaces_and_previews_round_trip_and_drop_the_defaults() {
    let text = "[workspaces]\ncount = 6\nanimation = \"wipe\"\n[previews]\nfps = 24\n";
    let s = load(text);
    assert_eq!(s.desktops, 6);
    assert_eq!(s.desktop_animation, "wipe");
    assert_eq!(s.desktop_animation_ms, 200, "absent: the default");
    assert_eq!(s.previews_fps, 24);

    let mut want = s.clone();
    want.desktops = 1;
    want.desktop_animation_ms = 500;
    want.previews_fps = 10;
    let out = saved(text, &want);
    assert_eq!(
        out, "[workspaces]\ncount = 1\nanimation = \"wipe\"\nanimation_ms = 500\n",
        "the emptied [previews] goes"
    );
    assert_eq!(load(&out), want);

    let base = want.clone();
    want.desktops = 4;
    want.desktop_animation = "none".into();
    want.desktop_animation_ms = 200;
    let out = save(&out, &want, &base).expect("parses");
    assert_eq!(out, "", "the emptied [workspaces] goes too");
}

#[test]
fn the_pager_mark_round_trips() {
    assert_eq!(load("").pager_mark, "light");
    let text = "[workspaces]\npager = \"tile\"\n";
    let s = load(text);
    assert_eq!(s.pager_mark, "tile");
    assert_eq!(saved(text, &s), text);
    let mut light = s.clone();
    light.pager_mark = "light".into();
    assert_eq!(saved(text, &light), "", "the default leaves the file");
    let odd = "[workspaces]\npager = \"box\"\n";
    let s = load(odd);
    assert_eq!(s.pager_mark, "box");
    assert_eq!(saved(odd, &s), odd, "an unknown value survives");
}

#[test]
fn taskbar_defaults_follow_the_files_interface() {
    for text in ["", "[appearance]\ninterface = \"blue\"\n"] {
        let s = load(text);
        assert_eq!(s.taskbar_buttons, "when_full", "{text:?}");
        assert!(
            !s.taskbar_pinned
                && !s.taskbar_small_icons
                && !s.taskbar_show_desktop
                && !s.taskbar_peek,
            "{text:?} turns every extra off but the tray arrow"
        );
        assert!(s.taskbar_tray_overflow, "{text:?}");
    }
    let g = load("[appearance]\ninterface = \"glass\"\n");
    assert_eq!(g.taskbar_buttons, "combine");
    assert!(g.taskbar_pinned && g.taskbar_show_desktop && g.taskbar_peek);
    assert!(g.taskbar_tray_overflow && !g.taskbar_small_icons);
    let set =
        load("[appearance]\ninterface = \"glass\"\n[taskbar]\nbuttons = \"never\"\npeek = false\n");
    assert_eq!(set.taskbar_buttons, "never");
    assert!(!set.taskbar_peek && set.taskbar_pinned);
}

#[test]
fn taskbar_keys_are_written_against_the_interfaces_defaults() {
    let glass = "[appearance]\ninterface = \"glass\"\n";
    let mut want = load(glass);
    want.taskbar_buttons = "when_full".into();
    want.taskbar_small_icons = true;
    let out = saved(glass, &want);
    assert_eq!(
        out,
        "[appearance]\ninterface = \"glass\"\n\n[taskbar]\nbuttons = \"when_full\"\nsmall_icons = true\n"
    );
    assert_eq!(load(&out), want);
    let base = want.clone();
    want.taskbar_buttons = "combine".into();
    let out = save(&out, &want, &base).expect("parses");
    assert!(!out.contains("buttons"), "back to Glass's default: {out}");

    // The same value under Classic is not its default, so it is written.
    let mut classic = load("");
    classic.taskbar_buttons = "combine".into();
    classic.taskbar_peek = true;
    let out = saved("", &classic);
    assert!(out.contains("buttons = \"combine\""), "{out}");
    assert!(out.contains("peek = true"), "{out}");
}

#[test]
fn onyxs_taskbar_defaults_follow_the_files_style() {
    let onyx = load("[appearance]\ninterface = \"glass\"\n[glass]\nstyle = \"onyx\"\n");
    assert_eq!(onyx.glass_style, "onyx");
    assert_eq!(onyx.taskbar_buttons, "never");
    assert!(onyx.taskbar_small_icons && !onyx.taskbar_pinned && !onyx.taskbar_show_desktop);
    assert!(onyx.taskbar_peek, "Onyx keeps Glass's peek");
}

#[test]
fn picking_onyx_moves_the_unset_taskbar_defaults_and_writes_only_the_style() {
    let glass = "[appearance]\ninterface = \"glass\"\n[taskbar]\npinned = true\n";
    let base = load(glass);
    let mut want = base.clone();
    want.glass_style = "onyx".into();
    switch_style(&mut want, "glass", glass);
    assert_eq!(want.taskbar_buttons, "never", "unset: Onyx's default");
    assert!(want.taskbar_small_icons && !want.taskbar_show_desktop);
    assert!(want.taskbar_pinned, "the file sets it");
    let out = save(glass, &want, &base).expect("parses");
    assert_eq!(
        out,
        "[appearance]\ninterface = \"glass\"\n[taskbar]\npinned = true\n\n[glass]\nstyle = \"onyx\"\n",
        "no Onyx default is pinned"
    );
    assert_eq!(load(&out), want);
    let base = want.clone();
    want.glass_style = "glass".into();
    switch_style(&mut want, "onyx", &out);
    assert_eq!(want.taskbar_buttons, "combine");
    assert!(!want.taskbar_small_icons && want.taskbar_show_desktop);
    assert_eq!(save(&out, &want, &base).expect("parses"), glass);
}

#[test]
fn a_taskbar_pick_equal_to_the_old_looks_default_is_written_after_a_switch() {
    let glass = "[appearance]\ninterface = \"glass\"\n";
    let base = load(glass);
    let mut want = base.clone();
    want.glass_style = "onyx".into();
    switch_style(&mut want, "glass", glass);
    want.taskbar_buttons = "combine".into();
    want.taskbar_show_desktop = true;
    let out = save(glass, &want, &base).expect("parses");
    for line in [
        "buttons = \"combine\"",
        "show_desktop_button = true",
        "style = \"onyx\"",
    ] {
        assert!(out.contains(line), "{line} is written: {out}");
    }
    assert_eq!(load(&out), want);

    let base = load("");
    let mut want = base.clone();
    want.interface = "glass".into();
    switch_interface(&mut want, "classic", "", &base);
    want.taskbar_buttons = "when_full".into();
    let out = save("", &want, &base).expect("parses");
    assert!(out.contains("buttons = \"when_full\""), "{out}");
    assert_eq!(load(&out).taskbar_buttons, "when_full");
}

/// Keys are written against the defaults of the interface in the file at Apply, which another writer may have switched.
#[test]
fn taskbar_keys_are_written_against_the_interface_on_disk_at_apply() {
    let glass = "[appearance]\ninterface = \"glass\"\n[taskbar]\nbuttons = \"never\"\n";
    let base = load(glass);
    let mut want = base.clone();
    want.taskbar_buttons = "combine".into();
    // Switched to Classic meanwhile: combine is not Classic's default,
    // so it is written rather than dropped.
    let classic = "[appearance]\ninterface = \"classic\"\n[taskbar]\nbuttons = \"never\"\n";
    let out = save(classic, &want, &base).expect("parses");
    assert!(out.contains("buttons = \"combine\""), "{out}");
    assert_eq!(load(&out).taskbar_buttons, "combine");
    // Still Glass: combine is its default, so the key goes.
    let out = save(glass, &want, &base).expect("parses");
    assert!(!out.contains("buttons"), "{out}");
}

#[test]
fn the_taskbar_position_is_written_only_off_the_bottom() {
    for i in ["classic", "blue", "glass"] {
        for edge in ["top", "left", "right"] {
            let text = format!("[appearance]\ninterface = \"{i}\"\n");
            let s = load(&text);
            assert_eq!(s.taskbar_position, "bottom", "{i}");
            let mut moved = s.clone();
            moved.taskbar_position = edge.into();
            let out = saved(&text, &moved);
            assert_eq!(
                out,
                format!("{text}\n[taskbar]\nposition = \"{edge}\"\n"),
                "{i} {edge}"
            );
            assert_eq!(load(&out), moved);
            let back = save(&out, &s, &moved).expect("parses");
            assert!(!back.contains("position"), "back at the bottom: {back}");
            assert_eq!(load(&back), s);
        }
    }
}

#[test]
fn the_taskbar_positions_are_the_edge_names() {
    use reprisekit::taskbar::Edge;
    let values: Vec<&str> = TASKBAR_POSITIONS.iter().map(|c| c.0).collect();
    let names: Vec<&str> = Edge::ALL.iter().map(|e| e.name()).collect();
    assert_eq!(values, names);
    assert_eq!(Settings::default().taskbar_position, Edge::default().name());
}

#[test]
fn the_auto_hide_keys_are_written_only_off_their_defaults() {
    for i in ["classic", "blue", "glass"] {
        let text = format!("[appearance]\ninterface = \"{i}\"\n");
        let s = load(&text);
        assert!(!s.taskbar_auto_hide, "{i}");
        assert!(
            s.taskbar_reveal_on_edge && s.taskbar_reveal_on_keys && s.taskbar_reveal_on_attention,
            "{i}"
        );
        let mut want = s.clone();
        want.taskbar_auto_hide = true;
        want.taskbar_reveal_on_keys = false;
        let out = saved(&text, &want);
        assert_eq!(
            out,
            format!("{text}\n[taskbar]\nauto_hide = true\nreveal_on_keys = false\n"),
            "{i}"
        );
        assert_eq!(load(&out), want);
        let back = save(&out, &s, &want).expect("parses");
        assert!(
            !back.contains("auto_hide") && !back.contains("reveal_on"),
            "back at the defaults: {back}"
        );
    }
}

#[test]
fn session_and_power_flags_write_their_own_tables() {
    let mut s = load("");
    s.session_restore = false;
    s.lock_on_sleep = false;
    s.hibernate = "zzz".into();
    s.clipboard_history = false;
    let out = saved("", &s);
    assert!(out.contains("[session]\nrestore = false\n"), "{out}");
    assert!(out.contains("[clipboard]\nhistory = false\n"), "{out}");
    assert!(out.contains("hibernate = \"zzz\"\n"), "{out}");
    assert!(out.contains("lock_on_sleep = false\n"), "{out}");
    assert_eq!(load(&out), s);
}

#[test]
fn every_click_method_choice_parses() {
    for (v, _) in CLICK_METHODS {
        assert!(repriseconf::config::ClickMethod::parse(v).is_some(), "{v}");
    }
    assert_eq!(
        CLICK_METHODS.len(),
        repriseconf::config::ClickMethod::ALL.len()
    );
}

#[test]
fn gesture_keys_save_into_their_table_and_drop_at_the_defaults() {
    let text = "# my pad\n[gestures]\ndistance = 600 # longer swipes\n";
    let base = load(text);
    assert_eq!((base.gestures_enabled, base.gesture_fingers), (true, 3));
    let want = Settings {
        gestures_enabled: false,
        gesture_fingers: 4,
        ..base.clone()
    };
    let out = save(text, &want, &base).unwrap();
    assert_eq!(
        out,
        "# my pad\n[gestures]\ndistance = 600 # longer swipes\nenabled = false\nfingers = 4\n"
    );
    assert_eq!(load(&out), want);
    assert_eq!(save(&out, &base, &want).unwrap(), text);
}

#[test]
fn every_gesture_finger_count_parses() {
    for (n, _) in GESTURE_FINGERS {
        let c = Config::parse(&format!("[gestures]\nfingers = {n}\n")).unwrap();
        assert_eq!(i64::from(c.gestures.fingers), *n);
    }
}

#[test]
fn scroll_speed_is_tenths_and_leaves_the_file_at_the_default() {
    let s = load("[mouse]\nscroll_speed = 2.5\n[touchpad]\nscroll_speed = 0.5\n");
    assert_eq!((s.mouse_scroll_speed, s.touchpad_scroll_speed), (25, 5));
    let mut s = load("");
    s.touchpad_scroll_speed = 15;
    let out = saved("", &s);
    assert_eq!(out, "[touchpad]\nscroll_speed = 1.5\n");
    s.touchpad_scroll_speed = 10;
    assert!(!saved(&out, &s).contains("scroll_speed"));
}

#[test]
fn pointer_speed_is_tenths_of_libinputs_float() {
    let text = "[mouse]\nspeed = -0.5\n[touchpad]\nspeed = 1\n";
    let s = load(text);
    assert_eq!(s.mouse_speed, -5);
    assert_eq!(s.touchpad_speed, 10);
    let mut s = load("");
    s.mouse_speed = 3;
    let out = saved("", &s);
    assert_eq!(out, "[mouse]\nspeed = 0.3\n");
    s.mouse_speed = 0;
    assert!(
        !saved(&out, &s).contains("speed"),
        "the default leaves the file"
    );
}

const PROGRAMS: &str = "[[global_shortcuts]]\napp = \"t\"\nid = \"talk\"\ndescription = \"Hold to talk\"\nkeys = \"Pause\"\n\
    [[global_shortcuts]]\napp = \"t\"\nid = \"mute\"\nkeys = \"\"\n\
    [portal]\nshortcuts_denied = [\"n\"]\n";

fn p(app: &str, id: &str, desc: &str, keys: &str) -> ProgramShortcut {
    ProgramShortcut {
        app: app.into(),
        id: id.into(),
        description: desc.into(),
        keys: keys.into(),
    }
}

#[test]
fn program_shortcuts_and_denials_load() {
    let s = load(PROGRAMS);
    assert_eq!(
        s.programs,
        [
            p("t", "talk", "Hold to talk", "Pause"),
            p("t", "mute", "", "")
        ]
    );
    assert_eq!(s.denied, ["n"]);
}

#[test]
fn rows_run_binds_then_programs_then_denials() {
    let s = load(PROGRAMS);
    let n = s.shortcuts.len();
    assert_eq!(row(&s, 0), Some(Row::Bind(0)));
    assert_eq!(row(&s, n), Some(Row::Program(0)));
    assert_eq!(row(&s, n + 2), Some(Row::Denied(0)));
    assert_eq!(row(&s, n + 3), None);
}

#[test]
fn forgetting_a_program_drops_all_its_shortcuts_or_its_denial() {
    let mut s = load(PROGRAMS);
    forget(&mut s, Row::Program(1));
    assert!(s.programs.is_empty(), "both of t's go");
    forget(&mut s, Row::Denied(0));
    assert!(s.denied.is_empty());
    let out = saved(PROGRAMS, &s);
    assert!(!out.contains("global_shortcuts"), "{out}");
    assert!(!out.contains("shortcuts_denied"), "{out}");
    assert!(!out.contains("[portal]"), "no bare header is left: {out}");
}

#[test]
fn a_changed_program_key_saves_in_place() {
    let mut s = load(PROGRAMS);
    s.programs[0].keys = "F9".into();
    let out = saved(PROGRAMS, &s);
    assert_eq!(load(&out).programs[0].keys, "F9");
    assert_eq!(load(&out).programs[1], p("t", "mute", "", ""));
}

#[test]
fn a_program_bound_while_the_sheet_was_open_survives_a_save() {
    let base = load(PROGRAMS);
    let mut want = base.clone();
    want.programs[0].keys = "F9".into();
    let now =
        format!("{PROGRAMS}[[global_shortcuts]]\napp = \"v\"\nid = \"ptt\"\nkeys = \"F10\"\n");
    let out = save(&now, &want, &base).unwrap();
    let after = load(&out);
    assert_eq!(after.programs[0].keys, "F9");
    assert!(
        after
            .programs
            .iter()
            .any(|e| e.app == "v" && e.keys == "F10"),
        "{out}"
    );
}

#[test]
fn a_program_key_may_be_empty_but_not_wrong() {
    let base = load(PROGRAMS);
    let mut s = base.clone();
    assert!(validate(&s, &base).is_ok());
    s.programs[0].keys = "Ctrl+Nope".into();
    assert!(validate(&s, &base).is_err());
    s.programs[0].keys = "Ctrl+Shift_L".into();
    assert_eq!(
        validate(&s, &base),
        Err("Hold to talk: A program shortcut ends in a key that is not a modifier.".into())
    );
    s.programs[0].keys = "Super+Shift+Escape".into();
    assert_eq!(
        validate(&s, &base),
        Err("Hold to talk: Super+Shift+Escape is kept by the desktop.".into())
    );
}

#[test]
fn a_program_key_that_types_text_is_refused_and_a_stored_one_shows_as_none() {
    let base = load(&PROGRAMS.replace("keys = \"Pause\"", "keys = \"Return\""));
    assert_eq!(base.programs[0].keys, "", "the compositor gives it no key");
    let mut s = base.clone();
    s.programs[0].keys = "a".into();
    assert_eq!(
        validate(&s, &base),
        Err("Hold to talk: a types text; add Ctrl, Alt or Super.".into())
    );
    s.programs[0].keys = "Alt+a".into();
    assert_eq!(validate(&s, &base), Ok(()));
}

#[test]
fn a_bad_program_key_from_the_file_does_not_block_apply() {
    let base = load(&PROGRAMS.replace("keys = \"Pause\"", "keys = \"Ctrl+Nope\""));
    let mut s = base.clone();
    s.desktops = 2;
    assert_eq!(validate(&s, &base), Ok(()), "the entry is as loaded");
    s.programs[0].keys = "Ctrl+Shift_L".into();
    assert!(validate(&s, &base).is_err(), "an edited entry is checked");
    s.programs[0].keys = "F9".into();
    assert_eq!(validate(&s, &base), Ok(()));
}

#[test]
fn shortcut_rows_read_as_plain_names() {
    assert_eq!(action_text("toggleframe", None), "Hide or show the frame");
    assert_eq!(action_text("exit", None), "Log off without asking");
    assert_eq!(action_text("spawn", Some("foot")), "Run foot");
    assert_eq!(action_text("spawn", None), "Run a command");
    assert_eq!(action_text("spawn", Some("")), "Run a command");
    assert_eq!(action_text(repriseconf::keybind::NONE, None), "Nothing");
    assert_eq!(action_text("bogus", None), "bogus");
}

#[test]
fn keys_for_names_the_bound_chords() {
    let d = Settings::default().shortcuts;
    assert_eq!(keys_for(&d, "launcher").as_deref(), Some("Super+Space"));
    assert_eq!(keys_for(&d, "overview").as_deref(), Some("Super+W"));
    assert_eq!(keys_for(&d, "flip").as_deref(), Some("Super+Tab"));
    assert_eq!(
        keys_for(&d, "next-layout").as_deref(),
        Some("Shift+Left Alt")
    );
    assert_eq!(keys_for(&d, "zoom-in").as_deref(), Some("Super+="));
    assert_eq!(keys_for(&[], "launcher"), None);
}

#[test]
fn quiet_hours_round_trip_and_refuse_equal_times() {
    let s = load("[notifications]\nquiet_hours = [\"22:30\", \"06:00\"]\nauto_dnd = false\n");
    assert_eq!(
        (s.quiet_hours.clone(), s.auto_dnd),
        (vec!["22:30".to_string(), "06:00".into()], false)
    );
    let out = save("", &s, &Settings::default()).unwrap();
    assert!(
        out.contains("quiet_hours = [\"22:30\", \"06:00\"]"),
        "{out}"
    );
    let off = Settings {
        quiet_hours: Vec::new(),
        ..s.clone()
    };
    let parsed = Config::parse(&save(&out, &off, &s).unwrap()).unwrap();
    assert!(parsed.notifications.quiet_hours.is_none());
    let same = Settings {
        quiet_hours: vec!["07:00".into(), "07:00".into()],
        ..Settings::default()
    };
    assert_eq!(
        validate(&same, &Settings::default()),
        Err("The quiet hours' From and To times must differ.".into())
    );
}

#[test]
fn apply_refuses_equal_dark_hours() {
    let s = Settings {
        dark_from: "08:00".into(),
        dark_to: "08:00".into(),
        ..Settings::default()
    };
    assert_eq!(
        validate(&s, &Settings::default()),
        Err("The dark hours must start and end at different times.".into())
    );
    let apart = Settings {
        dark_to: "20:00".into(),
        ..s
    };
    assert_eq!(validate(&apart, &Settings::default()), Ok(()));
}

/// The compositor drops equal quiet hours; a file holding them still opens and takes other changes.
#[test]
fn a_file_with_equal_quiet_hours_still_loads_and_applies() {
    let text = "[notifications]\nquiet_hours = [\"07:00\", \"07:00\"]\n";
    let s = load(text);
    assert_eq!(s.quiet_hours, ["07:00", "07:00"]);
    let bell = Settings {
        bell: false,
        ..s.clone()
    };
    assert_eq!(validate(&bell, &s), Ok(()));
    let out = save(text, &bell, &s).unwrap();
    assert!(out.contains("bell = false"), "{out}");
}

#[test]
fn the_file_adaptive_sync_is_kept_and_no_page_writes_it() {
    assert!(
        !keys()
            .iter()
            .any(|k| k.table.is_empty() && k.name == "adaptive_sync")
    );
    let d = Settings::default();
    let out = save(
        "adaptive_sync = true\n",
        &Settings {
            bell: !d.bell,
            ..d.clone()
        },
        &d,
    )
    .unwrap();
    assert!(out.contains("adaptive_sync = true"), "{out}");
}

#[test]
fn the_capture_settings_read_and_write_their_keys() {
    let text = "[recording]\ncodec = \"av1\"\nrate = \"constant\"\nbitrate = 3000\naudio_codec = \"flac\"\n[screenshot]\nformat = \"jxl\"\njxl_effort = 3\n";
    let s = load(text);
    assert_eq!(
        (s.recording_codec.as_str(), s.recording_rate.as_str()),
        ("av1", "constant")
    );
    assert_eq!(
        (s.recording_bitrate, s.recording_audio_codec.as_str()),
        (3000, "flac")
    );
    assert_eq!(
        (s.screenshot_format.as_str(), s.screenshot_jxl_effort),
        ("jxl", 3)
    );
    let d = Settings::default();
    assert_eq!(
        (
            d.recording_quality,
            d.recording_keyframe_interval,
            d.screenshot_jpg_quality
        ),
        (55, 4, 90),
        "the defaults are reprise-record's and the compositor's"
    );
    let saved = save("", &s, &d).unwrap();
    assert_eq!(load(&saved), s, "{saved}");
}

#[test]
fn the_screenshot_screen_reads_both_values_and_is_written_only_for_pointer() {
    assert_eq!(load("").screenshot_screen, "all");
    let pointer = load("[screenshot]\nscreen = \"pointer\"\n");
    assert_eq!(pointer.screenshot_screen, "pointer");
    let out = save("", &pointer, &Settings::default()).unwrap();
    assert!(out.contains("screen = \"pointer\""), "{out}");
    let all = Settings {
        screenshot_screen: "all".into(),
        ..pointer
    };
    let back = saved(&out, &all);
    assert!(
        !back.contains("screen ="),
        "the default leaves the key out: {back}"
    );
}

#[test]
fn the_capture_tables_list_each_value_in_the_configs_order() {
    use repriseconf::config::{PngCompression, ShotFormat};
    use repriseconf::recording::{AudioCodec, Codec, RateMode};
    use repriseconf::remote::EncoderChoice;
    let values = |c: &Choices| c.iter().map(|r| r.0).collect::<Vec<_>>();
    assert_eq!(values(VIDEO_CODECS), Codec::ALL.map(Codec::name));
    assert_eq!(values(AUDIO_CODECS), AudioCodec::ALL.map(AudioCodec::name));
    assert_eq!(values(RATE_MODES), RateMode::ALL.map(RateMode::name));
    assert_eq!(
        values(SHOT_FORMATS),
        ShotFormat::ALL.map(ShotFormat::extension)
    );
    assert_eq!(
        values(PNG_COMPRESSIONS),
        PngCompression::ALL.map(PngCompression::name)
    );
    assert_eq!(
        values(ENCODERS),
        EncoderChoice::ALL[..5]
            .iter()
            .map(|e| e.name())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        ENCODERS.last().map(|r| r.0),
        Some("software"),
        "the last row is the one the codec's CPU encoder names"
    );
}

#[test]
fn an_outputs_own_wallpaper_is_written_into_its_entry_and_its_comments_stay() {
    let text = "\
# mine
[[outputs]]
name = \"DP-1\"   # the desk monitor
mode = \"2560x1440\"
hdr_tweak = 3
";
    let base = load(text);
    assert!(base.output_wallpapers.is_empty());
    let mut want = base.clone();
    want.output_wallpapers = vec![
        crate::model::OutputWallpaper {
            name: "DP-1".into(),
            wallpaper: "/w/a.png".into(),
            position: "tile".into(),
        },
        crate::model::OutputWallpaper {
            name: "HDMI-A-1".into(),
            wallpaper: "reprise:tarn/dusk".into(),
            position: String::new(),
        },
    ];
    let saved = save(text, &want, &base).unwrap();
    assert!(
        saved.starts_with("# mine\n[[outputs]]\nname = \"DP-1\"   # the desk monitor\n"),
        "{saved}"
    );
    assert!(
        saved.contains("hdr_tweak = 3"),
        "an unknown key stays: {saved}"
    );
    assert!(
        saved.contains("wallpaper = \"/w/a.png\"\nwallpaper_position = \"tile\""),
        "{saved}"
    );
    assert_eq!(
        load(&saved).output_wallpapers,
        want.output_wallpapers,
        "{saved}"
    );
    let c = repriseconf::config::Config::parse(&saved.replace("hdr_tweak = 3\n", "")).unwrap();
    assert_eq!(
        c.wallpaper.output_image("HDMI-A-1"),
        Some(std::path::Path::new("reprise:tarn/dusk"))
    );
    assert_eq!(c.mode_for_output_name("DP-1").map(|m| m.width), Some(2560));

    let applied = load(&saved);
    let mut back = applied.clone();
    back.output_wallpapers.clear();
    let cleared = save(&saved, &back, &applied).unwrap();
    assert!(!cleared.contains("wallpaper"), "{cleared}");
    assert!(
        !cleared.contains("HDMI-A-1"),
        "an entry left with its name alone goes: {cleared}"
    );
    assert!(cleared.contains("mode = \"2560x1440\""), "{cleared}");
}

#[test]
fn an_output_without_an_entry_gets_none_for_a_key_it_drops() {
    let base = Settings {
        output_wallpapers: vec![crate::model::OutputWallpaper {
            name: "DP-2".into(),
            wallpaper: "/w/a.png".into(),
            position: String::new(),
        }],
        ..load("")
    };
    let want = Settings {
        output_wallpapers: Vec::new(),
        ..base.clone()
    };
    assert_eq!(save("", &want, &base).unwrap(), "");
}

#[test]
fn validate_names_the_window_rule_without_an_app_id() {
    use crate::windowrules::Rule;
    let rule = |app_id: &str| Rule {
        app_id: app_id.into(),
        ..Rule::default()
    };
    let s = Settings {
        window_rules: vec![rule("foot"), rule("  ")],
        ..Settings::default()
    };
    assert_eq!(
        validate(&s, &Settings::default()),
        Err("Window rule 2 needs an app ID.".to_string())
    );
    assert_eq!(validate(&s, &s), Ok(()), "a rule as loaded is left alone");
}

#[test]
fn a_scheme_picked_while_high_contrast_is_on_drops_the_look_its_off_puts_back() {
    let on = "[appearance]\ninterface = \"classic\"\ncolor_scheme = \"High Contrast #1\"\n\n\
              [accessibility]\nhigh_contrast_scheme = \"High Contrast #1\"\n\
              high_contrast_restore = \"blue\"\nhigh_contrast_restore_scheme = \"Olive Green\"\n";
    let base = load(on);
    let restore = |text: &str| {
        Config::parse(text)
            .unwrap()
            .accessibility
            .high_contrast_restore
    };
    let other = Settings {
        wallpaper: "/tmp/a.png".into(),
        ..base.clone()
    };
    assert!(
        restore(&save(on, &other, &base).unwrap()).is_some(),
        "a save that leaves the look keeps it"
    );
    let brick = Settings {
        color_scheme: "Brick".into(),
        ..base.clone()
    };
    let out = save(on, &brick, &base).unwrap();
    assert_eq!(restore(&out), None, "{out}");
    assert!(!out.contains("high_contrast_restore"), "{out}");
    assert!(out.contains("high_contrast_scheme"), "{out}");
    let back = Settings {
        color_scheme: "High Contrast #1".into(),
        ..brick.clone()
    };
    assert_eq!(restore(&save(&out, &back, &brick).unwrap()), None);
}

#[test]
fn delete_on_a_bind_paired_with_a_removed_default_drops_the_bind_and_keeps_the_default_off() {
    let mut s = load("");
    let e = (s.shortcuts.iter())
        .position(|b| b.keys == "Super+e")
        .unwrap();
    forget(&mut s, Row::Bind(e));
    s.shortcuts.push(Shortcut::new("Super+F9", "explorer", ""));
    let mut back = load(&saved("", &s));
    assert_eq!(back.shortcuts[e].keys, "Super+F9");
    assert_eq!(back.shortcuts[e].stands_for, Some("Super+e"));

    forget(&mut back, Row::Bind(e));
    assert_eq!(back.shortcuts[e], Shortcut::new("Super+e", "none", ""));
    assert!(!back.shortcuts.iter().any(|b| b.keys == "Super+F9"));
    forget(&mut back, Row::Bind(e));
    assert_eq!(back.shortcuts, default_shortcuts());
}
