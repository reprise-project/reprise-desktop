use super::*;

fn on<'a>(c: &'a Config, connector: &str) -> Option<&'a OutputConfig> {
    output_entry(&c.outputs, connector, connector)
}

#[test]
fn touchscreen_output_parses() {
    assert_eq!(Config::default().touchscreen.output, None);
    let c = Config::parse("[touchscreen]\noutput = \"DP-2\"\n").unwrap();
    assert_eq!(c.touchscreen.output.as_deref(), Some("DP-2"));
    let c = Config::parse("[touchscreen]\noutput = \"\"\n").unwrap();
    assert_eq!(c.touchscreen.output, None);
    assert!(Config::parse("[touchscreen]\nmap = \"DP-2\"\n").is_err());
}

#[test]
fn the_first_touchscreen_entry_that_matches_maps() {
    let c = Config::parse(
        "[[touchscreens]]\nname = \"ILITEK*\"\noutput = \"DP-2\"\n\n[[touchscreens]]\noutput = \"\"\n",
    )
    .unwrap();
    let entry = |name| find_touchscreen(&c.touchscreens, name).map(|t| t.output.as_deref());
    assert_eq!(entry("ILITEK ILITEK-TP"), Some(Some("DP-2")));
    assert_eq!(entry("ELAN Touchscreen"), Some(None), "the catch-all entry");
}

#[test]
fn tablets_parse_in_order_and_the_first_match_maps() {
    assert!(Config::default().tablets.is_empty());
    let c = Config::parse(
        "[[tablets]]\nname = \"Wacom Intuos*\"\noutput = \"DP-2\"\nkeep_aspect = true\n\n[[tablets]]\noutput = \"\"\n",
    )
    .unwrap();
    assert_eq!(
        c.tablets,
        [
            TabletConfig {
                name: "Wacom Intuos*".into(),
                output: Some("DP-2".into()),
                keep_aspect: true,
            },
            TabletConfig { name: "*".into(), output: None, keep_aspect: false },
        ]
    );
    let entry = |name| find_tablet(&c.tablets, name).map(|t| t.output.as_deref());
    assert_eq!(entry("Wacom Intuos S Pen"), Some(Some("DP-2")));
    assert_eq!(entry("Huion Tablet"), Some(None), "the catch-all entry");
    assert!(Config::parse("[[tablets]]\nmap = \"DP-2\"\n").is_err());
}

#[test]
fn an_entry_that_arranges_its_output_means_100_percent_without_a_scale() {
    let at = |keys: &str| {
        let text = format!("[[outputs]]\nname = \"eDP-1\"\n{keys}\n");
        on(&Config::parse(&text).unwrap(), "eDP-1").and_then(OutputConfig::set_scale)
    };
    for keys in ["position = [0, 0]", "mode = \"2880x1800\"", "transform = \"90\""] {
        assert_eq!(at(keys), Some(1.0), "{keys}");
        assert_eq!(at(&format!("{keys}\nscale = 2")), Some(2.0), "{keys}");
    }
    for keys in [
        "",
        "wallpaper = \"/a.png\"",
        "adaptive_sync = true",
        "icc_profile = \"/a.icc\"",
        "primary = true",
    ] {
        assert_eq!(at(keys), None, "{keys}");
    }
}

#[test]
fn outputs_section_parses_and_validates_scale() {
    let c = Config::parse(
        "[[outputs]]\nname = \"DP-1\"\nscale = 2\n\n[[outputs]]\nname = \"HDMI-A-1\"\nscale = 1\n",
    )
    .unwrap();
    assert_eq!(c.outputs.len(), 2);
    assert_eq!(c.outputs[0].name, "DP-1");
    assert_eq!(c.outputs[0].scale, Some(2.0));
    assert_eq!(on(&c, "DP-1").and_then(OutputConfig::set_scale), Some(2.0));
    assert_eq!(on(&c, "eDP-1").and_then(OutputConfig::set_scale), None);
    assert!(Config::default().outputs.is_empty());
    assert!(Config::parse("[[outputs]]\nname = \"DP-1\"\nscale = 0\n").is_err());
    assert!(Config::parse("[[outputs]]\nname = \"DP-1\"\nscale = 5\n").is_err());
    assert!(Config::parse("[[outputs]]\nname = \"DP-1\"\nscale = 0.5\n").is_err());
    assert!(Config::parse("[[outputs]]\nname = \"DP-1\"\nscale = 4.5\n").is_err());
    let at = |s: &str| {
        let c = Config::parse(&format!("[[outputs]]\nname = \"DP-1\"\nscale = {s}\n"));
        on(&c.unwrap(), "DP-1").and_then(OutputConfig::set_scale).unwrap()
    };
    assert_eq!(at("1.5"), 1.5);
    assert_eq!(at("1.75"), 1.75);
    assert_eq!(at("1.3"), 1.25, "rounded to the nearest quarter");
    assert_eq!(at("3.9"), 4.0);
    assert!(Config::parse("[[outputs]]\nscale = 2\n").is_err());
}

#[test]
fn adaptive_sync_is_a_bool_or_fullscreen_and_off_until_an_entry_sets_it() {
    let at = |keys: &str| {
        Config::parse(&format!("[[outputs]]\nname = \"DP-1\"\n{keys}\n"))
            .map(|c| on(&c, "DP-1").and_then(|o| o.adaptive_sync).unwrap_or_default())
    };
    for (keys, want) in [
        ("", VrrPolicy::Off),
        ("adaptive_sync = false", VrrPolicy::Off),
        ("adaptive_sync = true", VrrPolicy::On),
        ("adaptive_sync = \"fullscreen\"", VrrPolicy::Fullscreen),
    ] {
        assert_eq!(at(keys), Ok(want), "{keys}");
    }
    for bad in ["\"on\"", "\"auto\"", "1"] {
        assert!(at(&format!("adaptive_sync = {bad}")).is_err(), "{bad}");
    }
}

#[test]
fn output_position_and_primary_parse() {
    let c = Config::parse(
        "[[outputs]]\nname = \"DP-1\"\nposition = [-1280, 56]\n\n\
         [[outputs]]\nname = \"HDMI-A-1\"\nprimary = true\n\n\
         [[outputs]]\nname = \"DP-2\"\nprimary = true\n",
    )
    .unwrap();
    assert_eq!(on(&c, "DP-1").and_then(|o| o.position), Some((-1280, 56)));
    assert_eq!(on(&c, "HDMI-A-1").and_then(|o| o.position), None);
    assert_eq!(primary_output(&c.outputs, &[]), Some("HDMI-A-1"), "the first wins");
    let far = Config::parse("[[outputs]]\nname = \"DP-1\"\nposition = [0, 99999999]\n");
    assert!(far.unwrap_err().contains("position must be within"));
}

#[test]
fn output_transform_parses_by_wlr_randr_name() {
    let c = Config::parse("[[outputs]]\nname = \"DP-1\"\ntransform = \"90\"\n").unwrap();
    assert_eq!(on(&c, "DP-1").and_then(|o| o.transform), Some(Transform::Rotate90));
    assert_eq!(on(&c, "DP-2").and_then(|o| o.transform), None);
    for (name, t) in [
        ("normal", Transform::Normal),
        ("180", Transform::Rotate180),
        ("270", Transform::Rotate270),
        ("flipped", Transform::Flipped),
        ("flipped-90", Transform::Flipped90),
        ("flipped-180", Transform::Flipped180),
        ("flipped-270", Transform::Flipped270),
    ] {
        assert_eq!(Transform::parse(name), Some(t), "{name}");
        assert_eq!(t.name(), name);
    }
    assert!(Config::parse("[[outputs]]\nname = \"DP-1\"\ntransform = \"45\"\n").is_err());
}

#[test]
fn an_output_mode_prints_the_spelling_it_parses_from() {
    let mode = |width, height, refresh_mhz| OutputMode { width, height, refresh_mhz };
    for (mode, text) in [
        (mode(1920, 1080, Some(60_000)), "1920x1080@60"),
        (mode(1920, 1080, Some(59_940)), "1920x1080@59.94"),
        (mode(2560, 1440, Some(74_973)), "2560x1440@74.973"),
        (mode(1280, 800, None), "1280x800"),
    ] {
        assert_eq!(mode.to_string(), text);
        assert_eq!(OutputMode::parse(text), Ok(mode), "{text} parses back");
    }
}

#[test]
fn output_mode_parses_and_picks() {
    let c = Config::parse("[[outputs]]\nname = \"DP-1\"\nmode = \"1920x1080@59.94\"\n").unwrap();
    let m = on(&c, "DP-1").and_then(|o| o.mode).unwrap();
    assert_eq!((m.width, m.height, m.refresh_mhz), (1920, 1080, Some(59940)));
    assert_eq!(on(&c, "DP-2").and_then(|o| o.mode), None);
    assert_eq!(c.outputs[0].scale, None);
    for bad in
        ["1920", "0x1080", "1920x1080@0", "axb", "1920x1080@fast", "1920x1080@inf", "1920x1080@1e9"]
    {
        let text = format!("[[outputs]]\nname = \"DP-1\"\nmode = \"{bad}\"\n");
        assert!(Config::parse(&text).is_err(), "{bad}");
    }

    let offered = |width, height, refresh_mhz, preferred| OfferedMode {
        width,
        height,
        refresh_mhz,
        preferred,
    };
    let modes = [
        offered(2560, 1440, 144_000, true),
        offered(1920, 1080, 60_000, false),
        offered(1920, 1080, 120_000, false),
        offered(1920, 1080, 59_940, false),
    ];
    let any = OutputMode::parse("1920x1080").unwrap();
    assert_eq!(any.pick(&modes), Some(2), "highest refresh without a request");
    assert_eq!(m.pick(&modes), Some(3), "closest refresh to the request");
    assert_eq!(OutputMode::parse("1920x1080@75").unwrap().pick(&modes), Some(1));
    assert_eq!(OutputMode::parse("1280x720").unwrap().pick(&modes), None);
    let pref = [offered(1920, 1080, 120_000, false), offered(1920, 1080, 60_000, true)];
    assert_eq!(any.pick(&pref), Some(1));
}

#[test]
fn an_outputs_icc_profile_is_an_absolute_path_and_empty_is_none() {
    let c = Config::parse(
        "[[outputs]]\nname = \"DP-1\"\nicc_profile = \"/usr/share/color/icc/studio.icc\"\n\n[[outputs]]\nname = \"DP-2\"\nicc_profile = \"\"\n",
    )
    .unwrap();
    assert_eq!(
        on(&c, "DP-1").and_then(|o| o.icc_profile.as_deref()),
        Some(std::path::Path::new("/usr/share/color/icc/studio.icc"))
    );
    assert_eq!(on(&c, "DP-2").and_then(|o| o.icc_profile.as_deref()), None);
    assert_eq!(on(&c, "HDMI-A-1").and_then(|o| o.icc_profile.as_deref()), None);
    assert!(
        Config::parse("[[outputs]]\nname = \"DP-1\"\nicc_profile = \"studio.icc\"\n").is_err(),
        "a relative path is refused"
    );
}

#[test]
fn an_entry_that_names_its_monitor_counts_for_that_one_alone_and_wins() {
    const DELL: &str = "Dell Inc.|DELL U2720Q|A1";
    let named = |monitor: &str, scale: f32| OutputConfig {
        name: "DP-1".into(),
        monitor: Some(monitor.into()),
        scale: Some(scale),
        primary: true,
        ..Default::default()
    };
    let plain = |name: &str| OutputConfig { name: name.into(), ..Default::default() };
    let first = OutputConfig { scale: Some(1.0), ..plain("DP-1") };
    let list = [first, named(DELL, 2.0), named("LG||", 3.0), plain("DP-2")];
    let twin = format!("{DELL}|DP-1");
    for (connector, id, scale) in [
        ("DP-1", DELL, Some(2.0)),
        ("DP-1", &*twin, Some(2.0)),
        ("DP-1", "LG||", Some(3.0)),
        ("DP-1", "LG||77", Some(1.0)),
        ("DP-1", "DP-1", Some(1.0)),
        ("DP-2", DELL, None),
        ("DP-3", DELL, None),
    ] {
        let of = |list: &[OutputConfig]| output_entry(list, connector, id).and_then(|o| o.scale);
        assert_eq!(of(&list), scale, "{id} on {connector}");
        let copied = [named(&twin, 2.0)];
        assert_eq!(of(&copied), scale.filter(|s| *s == 2.0), "{id} on {connector}, as copied");
        let primary = primary_output(&list, &[(id.into(), connector.into())]);
        assert_eq!(primary, (scale > Some(1.0)).then_some("DP-1"), "{id} on {connector}");
    }
    assert_eq!(output_entry(&list[1..], "DP-1", "Other||"), None);
    let any = OutputConfig { primary: true, ..plain("DP-1") };
    let both = [named(DELL, 2.0), any];
    let at = |id: &str| primary_output(&both[1..], &[(id.into(), "DP-1".into())]);
    assert_eq!([at("Other||"), at(DELL)], [Some("DP-1"); 2]);
    let mut beaten = both;
    beaten[0].primary = false;
    assert_eq!(primary_output(&beaten, &[(DELL.into(), "DP-1".into())]), None);
    assert_eq!(primary_output(&beaten, &[]), Some("DP-1"), "not connected, as ever");
}
