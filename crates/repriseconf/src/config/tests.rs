use super::parse::{home_path, wallpaper_image};
use super::*;
use reprisekit::theme::Color;
use std::path::{Path, PathBuf};

mod appearance;
mod outputs;

/// Every `key = value` line of config.example.toml, commented out or not, as (`section.key`, the
/// value, a file of that line alone). Entries of lists and tables of other readers are left out.
fn example_lines() -> Vec<(String, &'static str, String)> {
    let (mut lines, mut section) = (Vec::new(), "");
    for line in include_str!("../../../../config.example.toml").lines() {
        let line = line.strip_prefix("# ").unwrap_or(line);
        if let Some((name, _)) = line.strip_prefix('[').and_then(|l| l.split_once(']')) {
            section = name;
            continue;
        }
        // A blank line ends a table; prose about the binds follows the last one.
        if line.is_empty() && !section.is_empty() {
            section = "[";
        }
        let Some((key, value)) = line.split_once(" = ") else { continue };
        let word = |k: &str| k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
        if section.starts_with('[') || section.starts_with("recycle_bin") || !word(key) {
            continue;
        }
        let value = value.split(" #").next().unwrap().trim_end();
        lines.push(match section {
            "" => (key.into(), value, format!("{line}\n")),
            _ => (format!("{section}.{key}"), value, format!("[{section}]\n{line}\n")),
        });
    }
    lines
}

/// Lines of config.example.toml that show a use of the key, which is unset by default.
const SAMPLES: [&str; 20] = [
    "task_manager",
    "desktop_widgets",
    "appearance.color_scheme",
    "appearance.dark_color_scheme",
    "wallpaper.image",
    "wallpaper.desktops",
    "wallpaper.slideshow",
    "glass.onyx_menu",
    "touchscreen.output",
    "power.locker",
    "lock.away_device",
    "screensaver.folder",
    "idle.battery.screen_off_after",
    "idle.battery.suspend_after",
    "display.gpu",
    "workspaces.names",
    "accessibility.high_contrast_scheme",
    "accessibility.high_contrast_restore",
    "session.exclude",
    "window_snapping.layouts",
];

#[test]
fn every_line_of_the_example_is_a_default_and_every_switch_works() {
    let looks = [Interface::Classic, Interface::Glass].map(|i| {
        let head = format!("[appearance]\ninterface = \"{}\"\n", i.name());
        let default = Config::parse(&head).unwrap();
        (head, default)
    });
    let mut turned: Vec<(String, Config)> = vec![(String::new(), Config::default())];
    for (key, value, line) in example_lines() {
        // Refused alone: the two go together.
        if matches!(key.as_str(), "night_light.latitude" | "night_light.longitude") {
            continue;
        }
        let is_default = looks.iter().any(|(head, default)| {
            let text = match line.strip_prefix("[appearance]\n") {
                _ if key == "appearance.interface" => line.clone(),
                Some(rest) => format!("{head}{rest}"),
                None => format!("{line}{head}"),
            };
            Config::parse(&text).unwrap_or_else(|e| panic!("{line}{e}")) == *default
        });
        assert_eq!(is_default, !SAMPLES.contains(&key.as_str()), "{line}");
        let other = match value {
            "true" => "false",
            "false" => "true",
            _ => continue,
        };
        let c = Config::parse(&line.replacen(value, other, 1)).unwrap();
        // Under Classic a switch that is on under Glass is off already: the line itself turns it.
        let c = if c == turned[0].1 { Config::parse(&line).unwrap() } else { c };
        let same = turned.iter().find(|(_, t)| *t == c);
        assert!(same.is_none(), "{key} does the same as {:?}", same.unwrap().0);
        turned.push((key, c));
    }
}

#[test]
fn tables_other_programs_read_parse() {
    assert!(Config::parse("[portal]\nshortcuts_denied = [\"com.example.App\"]\n").is_ok());
    assert!(Config::parse("[remote_desktop]\nport = 3390\n").is_ok());
}

#[test]
fn the_thumbnail_cache_table_parses() {
    assert!(Config::parse("[thumbnail_cache]\nenabled = false\nmax_mb = 64\n").is_ok());
}

#[test]
fn focus_prompts_default_to_the_kde_password_services_and_a_list_replaces_them() {
    let c = Config::parse("").unwrap();
    assert_eq!(c.focus.prompts, ["ksecretd", "kiod6"]);
    let c = Config::parse("[focus]\nprompts = [\"/opt/x/bin/askpass\"]\n").unwrap();
    assert_eq!(c.focus.prompts, ["/opt/x/bin/askpass"]);
    let c = Config::parse("[focus]\nprompts = []\n").unwrap();
    assert!(c.focus.prompts.is_empty());
}

#[test]
fn a_bare_prompt_name_matches_only_a_package_installed_file() {
    let m = |entry: &str, exe: &str| prompt_matches(entry, exe.as_bytes());
    assert!(m("kiod6", "/usr/lib/kf6/kiod6"));
    assert!(m("kiod6", "/usr/lib/x86_64-linux-gnu/libexec/kf6/kiod6"));
    assert!(m("ksecretd", "/usr/bin/ksecretd (deleted)"));
    assert!(!m("ksecretd", "/home/user/bin/ksecretd"), "a copy the user can write");
    assert!(!m("ksecretd", "/usr/local/bin/ksecretd"));
    assert!(!m("ksecretd", "/tmp/usr/bin/ksecretd"));
    assert!(!m("ksecretd", "/usr/bin/xksecretd"));
    assert!(!m("kf6/kiod6", "/usr/lib/kf6/kiod6"), "a name holds no directory");
    assert!(!m("", "/usr/bin/"));
}

#[test]
fn an_absolute_prompt_path_matches_that_file_alone() {
    let m = |entry: &str, exe: &str| prompt_matches(entry, exe.as_bytes());
    assert!(m("/opt/x/bin/askpass", "/opt/x/bin/askpass"));
    assert!(!m("/opt/x/bin/askpass", "/opt/y/bin/askpass"));
    assert!(!m("/usr/bin/ksecretd", "/usr/lib/ksecretd"));
}

#[test]
fn idle_section_parses_and_defaults() {
    let c = Config::parse("[idle]\nlock_after = 10\n").unwrap();
    assert_eq!(c.idle.lock_after, 10);
    assert_eq!(c.idle.screen_off_after, 900);
    let c = Config::parse("[idle]\nlock_after = 0\nscreen_off_after = 0\nlock_fade = 3\n").unwrap();
    assert_eq!(
        c.idle,
        IdleConfig {
            lock_after: 0,
            screen_off_after: 0,
            blank_after: 0,
            suspend_after: 0,
            lock_fade: 3,
        }
    );
    assert!(Config::parse("[idle]\nlock_after = -1\n").is_err());
    assert_eq!(
        Config::parse("[idle]\nlock_after = 4294967296\n").unwrap_err(),
        "idle.lock_after must be 0..=4294967295, got 4294967296"
    );
    assert!(Config::parse("[idle]\nbogus = 1\n").is_err());
    assert_eq!(Config::default().idle, IdleConfig::default());
}

#[test]
fn idle_battery_overrides_fall_back_to_idle() {
    let c = Config::parse("[idle]\nscreen_off_after = 100\n[idle.battery]\nsuspend_after = 5\n")
        .unwrap();
    assert_eq!(
        c.idle_for(true),
        IdleConfig {
            lock_after: 600,
            screen_off_after: 100,
            blank_after: 0,
            suspend_after: 5,
            lock_fade: 0,
        }
    );
    assert_eq!(c.idle_for(false).suspend_after, 0);
    assert_eq!(c.idle_for(false).screen_off_after, 100);
    assert!(Config::parse("[idle.battery]\nsuspend_after = -1\n").is_err());
    assert!(Config::parse("[idle.battery]\nbogus = 1\n").is_err());
    assert_eq!(Config::default().idle_for(true), IdleConfig::default());
}

#[test]
fn an_unknown_power_action_is_answered_with_the_known_ones() {
    assert_eq!(
        PowerAction::parse("bogus").unwrap_err(),
        "unknown power action \"bogus\"; one of nothing, screen_off, lock, standby, hibernate, \
         turnoff, ask"
    );
}

#[test]
fn power_keys_parse() {
    let c = Config::parse(
        "[power]\nhibernate = \"h\"\nlid_close = \"screen_off\"\npower_button = \"nothing\"\n\
         sleep_button = \"hibernate\"\nbattery_low = 20\nbattery_critical = 5\n\
         critical_action = \"turnoff\"\nalways_show_icon = true\nlow_battery_saver = false\n",
    )
    .unwrap();
    assert_eq!(c.power.hibernate, "h");
    assert_eq!(c.power.lid_close, PowerAction::ScreenOff);
    assert_eq!(c.power.power_button, PowerAction::Nothing);
    assert_eq!(c.power.sleep_button, PowerAction::Hibernate);
    assert_eq!(c.power.battery_low, 20);
    assert_eq!(c.power.battery_critical, 5);
    assert_eq!(c.power.critical_action, PowerAction::TurnOff);
    assert!(c.power.always_show_icon);
    assert!(!c.power.low_battery_saver);
    assert!(Config::parse("[power]\nlid_close = \"bogus\"\n").is_err());
    assert!(Config::parse("[power]\ncritical_action = \"ask\"\n").is_err());
    assert!(Config::parse("[power]\nbattery_low = 101\n").is_err());
    let d = Config::default().power;
    assert_eq!(d.power_button, PowerAction::Ask);
    assert_eq!(d.lid_close, PowerAction::Standby);
    assert!(d.lock_on_sleep);
    assert!(d.low_battery_saver);
    let c = Config::parse("[power]\nlock_on_sleep = false\n").unwrap();
    assert!(!c.power.lock_on_sleep);
    assert_eq!(d.locker, "");
    let c = Config::parse("[power]\nlocker = \"swaylock -f\"\n").unwrap();
    assert_eq!(c.power.locker, "swaylock -f");
}

#[test]
fn previews_default_on_and_each_turns_off() {
    assert_eq!(Config::default().previews, PreviewsConfig { taskbar: true, fps: 10 });
    let c = Config::parse("[previews]\ntaskbar = false\n").unwrap();
    assert!(!c.previews.taskbar);
    assert_eq!(Config::parse("[previews]\nfps = 30\n").unwrap().previews.fps, 30);
    assert!(Config::parse("[previews]\nfps = 0\n").is_err());
    assert!(Config::parse("[previews]\nfps = 61\n").is_err());
    assert!(Config::parse("[previews]\nfps = 12.5\n").is_err());
    assert!(Config::parse("[previews]\ncolour = true\n").is_err());
    assert!(
        Config::parse("[previews]\nswitcher = false\n").is_err(),
        "the Alt+Tab preview lives in [switcher] now"
    );
}

#[test]
fn switcher_keys_follow_the_interface() {
    let classic = Config::default().switcher;
    assert_eq!(
        classic,
        SwitcherConfig {
            style: SwitcherStyle::Icons,
            preview: true,
            desktop: false,
            peek: false,
            flip: false,
            size: reprisekit::switcher::Size::Small,
        }
    );
    let glass = Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap().switcher;
    assert_eq!(
        glass,
        SwitcherConfig {
            style: SwitcherStyle::Thumbnails,
            preview: true,
            desktop: true,
            peek: true,
            flip: true,
            size: reprisekit::switcher::Size::Small,
        }
    );
    let blue = Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap().switcher;
    assert_eq!(blue, classic);
}

#[test]
fn switcher_keys_override_the_interface() {
    let c = Config::parse(
        "[appearance]\ninterface = \"glass\"\n[switcher]\nstyle = \"icons\"\n\
         preview = false\ndesktop = false\npeek = false\nflip = false\n",
    )
    .unwrap();
    assert_eq!(
        c.switcher,
        SwitcherConfig {
            style: SwitcherStyle::Icons,
            preview: false,
            desktop: false,
            peek: false,
            flip: false,
            size: reprisekit::switcher::Size::Small,
        }
    );
    let c = Config::parse("[switcher]\nstyle = \"thumbnails\"\ndesktop = true\n").unwrap();
    assert_eq!((c.switcher.style, c.switcher.desktop), (SwitcherStyle::Thumbnails, true));
    assert!(Config::parse("[switcher]\nstyle = \"cards\"\n").is_err());
    assert_eq!(
        Config::parse("[switcher]\nsize = \"large\"\n").unwrap().switcher.size,
        reprisekit::switcher::Size::Large
    );
    assert_eq!(
        Config::parse("[switcher]\nsize = \"huge\"\n").unwrap().switcher.size,
        reprisekit::switcher::Size::Huge
    );
    assert!(Config::parse("[switcher]\nsize = \"giant\"\n").is_err());
}

#[test]
fn the_hot_corner_is_off_until_a_corner_is_named() {
    assert_eq!(Config::default().hot_corner, HotCorner::None);
    let c = Config::parse("[overview]\nhot_corner = \"top-left\"\n").unwrap();
    assert_eq!(c.hot_corner, HotCorner::TopLeft);
    assert!(Config::parse("[overview]\nhot_corner = \"middle\"\n").is_err());
}

#[test]
fn gestures_take_three_fingers_until_told_four() {
    let d = Config::default().gestures;
    assert_eq!((d.enabled, d.fingers), (true, 3));
    let c = Config::parse("[gestures]\nenabled = false\nfingers = 4\n").unwrap();
    assert_eq!((c.gestures.enabled, c.gestures.fingers), (false, 4));
    assert!(Config::parse("[gestures]\nfingers = 2\n").is_err());
}

#[test]
fn gesture_tuning_defaults_and_ranges() {
    let d = Config::default().gestures;
    assert_eq!((d.distance, d.commit_at, d.flick_speed), (400, 30, 300));
    let c = Config::parse("[gestures]\ndistance = 600\ncommit_at = 50\nflick_speed = 800\n")
        .unwrap()
        .gestures;
    assert_eq!((c.distance, c.commit_at, c.flick_speed), (600, 50, 800));
    for bad in [
        "distance = 99",
        "distance = 2001",
        "commit_at = 4",
        "commit_at = 96",
        "flick_speed = 49",
        "flick_speed = 5001",
        "flick_speed = -1",
    ] {
        assert!(Config::parse(&format!("[gestures]\n{bad}\n")).is_err(), "{bad}");
    }
}

#[test]
fn display_gpu_takes_an_absolute_device_path() {
    assert_eq!(Config::default().gpu, None);
    let c = Config::parse("[display]\ngpu = \"/dev/dri/card1\"\n").unwrap();
    assert_eq!(c.gpu, Some("/dev/dri/card1".into()));
    assert!(Config::parse("[display]\ngpu = \"card1\"\n").is_err());
    assert!(Config::parse("[display]\ngpu = \"\"\n").is_err());
}

#[test]
fn display_all_gpus_is_off_unless_set() {
    assert!(!Config::default().all_gpus);
    assert!(!Config::parse("[display]\ngpu = \"/dev/dri/card1\"\n").unwrap().all_gpus);
    assert!(Config::parse("[display]\nall_gpus = true\n").unwrap().all_gpus);
}

#[test]
fn the_shm_gpu_copy_is_off_unless_turned_on() {
    assert!(!Config::default().shm_gpu_copy);
    assert!(Config::parse("[display]\nshm_gpu_copy = true\n").unwrap().shm_gpu_copy);
}

#[test]
fn x11_programs_draw_at_scale_1_unless_native_scale_is_turned_on() {
    assert!(!Config::default().xwayland_native_scale);
    assert!(
        Config::parse("[display]\nxwayland_native_scale = true\n").unwrap().xwayland_native_scale
    );
}

#[test]
fn overlay_planes_are_on_unless_turned_off() {
    assert!(Config::default().overlay_planes);
    assert!(!Config::parse("[display]\noverlay_planes = false\n").unwrap().overlay_planes);
}

#[test]
fn auto_rotate_is_on_unless_turned_off() {
    assert!(Config::default().auto_rotate);
    assert!(!Config::parse("[display]\nauto_rotate = false\n").unwrap().auto_rotate);
}

#[test]
fn notification_sounds_default_on() {
    assert!(Config::default().notifications.sound);
    let c = Config::parse("[notifications]\nsound = false\n").unwrap();
    assert!(!c.notifications.sound);
}

#[test]
fn sounds_play_from_the_freedesktop_theme_and_the_bell_and_events_sound_by_default() {
    let d = Config::default().sounds;
    assert_eq!((d.theme.as_str(), d.bell, d.events), ("freedesktop", true, true));
    assert_eq!(Config::parse("[sounds]\n").unwrap().sounds, d);
    let c = Config::parse("[sounds]\ntheme = \"ocean\"\nbell = false\n").unwrap();
    assert_eq!((c.sounds.theme.as_str(), c.sounds.bell), ("ocean", false));
    assert!(c.sounds.events, "the bell has a key of its own");
    assert!(!Config::parse("[sounds]\nevents = false\n").unwrap().sounds.events);
    assert!(!d.allow_boost, "volumes stop at 100 % by default");
    assert!(Config::parse("[sounds]\nallow_boost = true\n").unwrap().sounds.allow_boost);
    assert!(Config::parse("[sounds]\ntheme = \"../x\"\n").is_err());
}

#[test]
fn a_connecting_audio_device_takes_playback_by_default() {
    assert_eq!(Config::default().sounds.on_connect, OnConnect::Playback);
    for c in OnConnect::ALL {
        let text = format!("[sounds]\non_connect = \"{}\"\n", c.name());
        assert_eq!(Config::parse(&text).unwrap().sounds.on_connect, c);
    }
    assert!(Config::parse("[sounds]\non_connect = \"always\"\n").is_err());
}

#[test]
fn auto_dnd_is_on_by_default_and_turns_off() {
    assert!(Config::default().notifications.auto_dnd);
    let c = Config::parse("[notifications]\nauto_dnd = false\n").unwrap();
    assert!(!c.notifications.auto_dnd);
}

#[test]
fn quiet_hours_run_past_midnight_and_are_off_by_default() {
    assert_eq!(Config::default().notifications.quiet_hours, None);
    let c = Config::parse("[notifications]\nquiet_hours = [\"22:00\", \"07:00\"]\n").unwrap();
    let n = &c.notifications;
    assert_eq!(n.quiet_hours, Some((22 * 60, 7 * 60)));
    assert!(n.quiet_at(23 * 60) && n.quiet_at(0) && n.quiet_at(7 * 60 - 1));
    assert!(!n.quiet_at(7 * 60) && !n.quiet_at(12 * 60) && !n.quiet_at(22 * 60 - 1));
    let day = Config::parse("[notifications]\nquiet_hours = [\"09:00\", \"17:30\"]\n").unwrap();
    assert!(day.notifications.quiet_at(9 * 60) && !day.notifications.quiet_at(17 * 60 + 30));
    for bad in [r#"["22:00"]"#, r#"["22:00", "22:00"]"#, r#"["25:00", "07:00"]"#] {
        let text = format!("[notifications]\nquiet_hours = {bad}\n");
        assert!(Config::parse(&text).is_err(), "{bad} is refused");
    }
    let off = Config::parse("[notifications]\nquiet_hours = []\n").unwrap();
    assert_eq!(off.notifications.quiet_hours, None);
}

#[test]
fn per_program_switches_match_ignoring_case_and_default_to_everything_on() {
    let all = Config::default().notifications;
    assert!(all.shows_balloons("discord") && all.plays_sounds("discord"));
    let text =
        "[notifications]\nno_balloons = [\"discord\"]\nno_sounds = [\"org.mozilla.Thunderbird\"]\n";
    let n = Config::parse(text).unwrap().notifications;
    assert!(!n.shows_balloons("Discord"), "no_balloons matches any case");
    assert!(n.plays_sounds("discord"), "no_balloons keeps the sound switch");
    assert!(n.shows_balloons("org.mozilla.Thunderbird"));
    assert!(!n.plays_sounds("org.mozilla.thunderbird"));
}

#[test]
fn set_program_listed_adds_once_and_drops_every_spelling() {
    let mut list = vec!["Discord".to_string(), "mail".to_string(), "discord".to_string()];
    assert!(!set_program_listed(&mut list, "DISCORD", true), "already listed");
    assert!(set_program_listed(&mut list, "discord", false));
    assert_eq!(list, ["mail"]);
    assert!(set_program_listed(&mut list, "chat", true));
    assert_eq!(list, ["mail", "chat"]);
}

#[test]
fn a_key_listed_without_its_desktop_suffix_still_names_the_program() {
    let mut list = vec!["org.telegram".to_string()];
    assert!(program_listed(&list, "org.telegram.desktop"));
    assert!(!program_listed(&list, "org.telegram.web"));
    assert!(!program_listed(&["org.telegram.desktop".to_string()], "org.telegram"));
    assert!(set_program_listed(&mut list, "org.telegram.desktop", false));
    assert!(list.is_empty(), "turning it back on drops the old spelling");
}

#[test]
fn screenshot_save_defaults_on_and_is_configurable() {
    assert!(Config::default().screenshot.save);
    let c = Config::parse("[screenshot]\nsave = false\n").unwrap();
    assert!(!c.screenshot.save);
    assert!(Config::parse("[screenshot]\nfolder = \"x\"\n").is_err());
    assert!(!Config::default().screenshot.record_sound);
    let c = Config::parse("[screenshot]\nrecord_sound = true\n").unwrap();
    assert!(c.screenshot.record_sound && c.screenshot.save);
    assert!(!c.screenshot.record_microphone, "the microphone stays off");
    let c = Config::parse("[screenshot]\nrecord_microphone = true\n").unwrap();
    assert!(c.screenshot.record_microphone && !c.screenshot.record_sound);
}

#[test]
fn prtsc_takes_every_screen_unless_the_screen_under_the_pointer_is_set() {
    use super::ShotScreen;
    assert_eq!(Config::default().screenshot.screen, ShotScreen::All);
    let c = Config::parse("[screenshot]\nscreen = \"pointer\"\n").unwrap();
    assert_eq!(c.screenshot.screen, ShotScreen::Pointer);
    assert!(Config::parse("[screenshot]\nscreen = \"focused\"\n").is_err());
}

#[test]
fn the_screenshot_file_format_defaults_to_png_at_default_compression() {
    let s = Config::default().screenshot;
    assert_eq!(
        (s.format, s.png_compression, s.jpg_quality),
        (ShotFormat::Png, reprisefs::stillfile::PngLevel::Default, 90)
    );
    assert_eq!((s.jxl_lossless, s.jxl_quality, s.jxl_effort), (true, 90, 7));
    let c = Config::parse("[screenshot]\nformat = \"jxl\"\njxl_lossless = false\njxl_effort = 3\n")
        .unwrap()
        .screenshot;
    assert_eq!((c.format, c.jxl_lossless, c.jxl_effort), (ShotFormat::Jxl, false, 3));
    let c = Config::parse(
        "[screenshot]\nformat = \"jpg\"\npng_compression = \"best\"\njpg_quality = 75\njxl_quality = 1\n",
    )
    .unwrap()
    .screenshot;
    assert_eq!(
        (c.format, c.png_compression, c.jpg_quality, c.jxl_quality),
        (ShotFormat::Jpg, reprisefs::stillfile::PngLevel::Best, 75, 1)
    );
    assert_eq!(ShotFormat::ALL.map(ShotFormat::name), ["png", "jpg", "jxl"]);
    for bad in [
        "format = \"webp\"",
        "jpg_quality = 0",
        "jxl_quality = 101",
        "jxl_effort = 10",
        "png_compression = \"max\"",
    ] {
        let key = bad.split(' ').next().unwrap();
        let err = Config::parse(&format!("[screenshot]\n{bad}\n")).unwrap_err();
        assert!(err.contains(key), "{bad}: {err}");
    }
}

#[test]
fn the_screenshot_delay_defaults_to_none_and_is_cut_to_0_to_10_seconds() {
    assert_eq!(Config::default().screenshot.delay, 0);
    for (v, want) in [(3, 3), (10, 10), (11, 10), (600, 10), (-1, 0)] {
        let c = Config::parse(&format!("[screenshot]\ndelay = {v}\n")).unwrap();
        assert_eq!(c.screenshot.delay, want, "delay = {v}");
    }
}

#[test]
fn bounce_keys_visual_bell_and_locate_pointer_parse_and_default_off() {
    let d = Config::default().accessibility;
    assert!(!d.bounce_keys && !d.locate_pointer);
    assert_eq!(d.bounce_keys_delay, 500);
    assert_eq!(d.visual_bell, VisualBell::None);
    let c = Config::parse(
        "[accessibility]\nbounce_keys = true\nbounce_keys_delay = 0.1\n\
         visual_bell = \"screen\"\nlocate_pointer = true\n",
    )
    .unwrap()
    .accessibility;
    assert!(c.bounce_keys && c.locate_pointer);
    assert_eq!(c.bounce_keys_delay, 100);
    assert_eq!(c.visual_bell, VisualBell::Screen);
    for bad in ["bounce_keys_delay = 0.05", "bounce_keys_delay = 2.5", "visual_bell = \"flash\""] {
        assert!(Config::parse(&format!("[accessibility]\n{bad}\n")).is_err(), "{bad} is refused");
    }
}

#[test]
fn the_high_contrast_shortcut_keys_read_its_switch_scheme_and_restore() {
    use reprisekit::glass::contrast::Contrast;
    use reprisekit::interface::Interface;
    let d = Config::default().accessibility;
    assert!(d.high_contrast_shortcut);
    assert_eq!((d.high_contrast_scheme, d.high_contrast_restore), (None, None));
    let c = Config::parse(
        "[accessibility]\nhigh_contrast_shortcut = false\n\
         high_contrast_scheme = \"High Contrast White\"\n\
         high_contrast_restore = \"blue\"\nhigh_contrast_restore_scheme = \"Brick\"\n",
    )
    .unwrap()
    .accessibility;
    assert!(!c.high_contrast_shortcut);
    assert_eq!(c.high_contrast_scheme, Some(Contrast::White));
    assert_eq!(c.high_contrast_restore, Some((Interface::Blue, Some("Brick".into()))));
    for bad in ["high_contrast_scheme = \"Brick\"", "high_contrast_restore = \"aqua\""] {
        assert!(Config::parse(&format!("[accessibility]\n{bad}\n")).is_err(), "{bad} is refused");
    }
}

#[test]
fn the_key_aids_are_off_with_their_shortcuts_on_by_default() {
    let d = Config::default().accessibility;
    assert!(!d.sticky_keys && !d.slow_keys);
    assert!(d.sticky_lock && d.sticky_two_keys_off && d.shortcuts);
    assert_eq!(d.slow_keys_delay, 1000);
    let c = Config::parse(
        "[accessibility]\nsticky_keys = true\nsticky_lock = false\n\
         sticky_two_keys_off = false\nslow_keys = true\nslow_keys_delay = 0.3\n\
         shortcuts = false\n",
    )
    .unwrap()
    .accessibility;
    assert!(c.sticky_keys && c.slow_keys);
    assert!(!c.sticky_lock && !c.sticky_two_keys_off && !c.shortcuts);
    assert_eq!(c.slow_keys_delay, 300);
    for bad in ["slow_keys_delay = 0.2", "slow_keys_delay = 2.5", "sticky = true"] {
        assert!(Config::parse(&format!("[accessibility]\n{bad}\n")).is_err(), "{bad} is refused");
    }
}

#[test]
fn mouse_keys_and_the_text_size_parse_within_their_ranges() {
    let d = Config::default().accessibility;
    assert!(!d.mouse_keys && d.mouse_keys_num_lock);
    assert_eq!((d.mouse_keys_speed, d.mouse_keys_acceleration), (400, 1000));
    assert_eq!(d.text_size, 100);
    let c = Config::parse(
        "[accessibility]\nmouse_keys = true\nmouse_keys_speed = 800\n\
         mouse_keys_acceleration = 0.5\nmouse_keys_num_lock = false\ntext_size = 150\n",
    )
    .unwrap()
    .accessibility;
    assert!(c.mouse_keys && !c.mouse_keys_num_lock);
    assert_eq!((c.mouse_keys_speed, c.mouse_keys_acceleration), (800, 500));
    assert_eq!(c.text_size, 150);
    for bad in [
        "mouse_keys_speed = 10",
        "mouse_keys_speed = 5000",
        "mouse_keys_acceleration = -1.0",
        "mouse_keys_acceleration = 6.0",
        "text_size = 75",
        "text_size = 140",
        "text_size = 225",
    ] {
        assert!(Config::parse(&format!("[accessibility]\n{bad}\n")).is_err(), "{bad} is refused");
    }
}

#[test]
fn menus_fade_unless_told_to_slide_or_keep_still() {
    let opening = |text: &str| Config::parse(text).unwrap().menu_opening();
    assert_eq!(opening(""), MenuAnimation::Fade);
    assert_eq!(opening("[appearance]\ninterface = \"glass\"\n"), MenuAnimation::Fade);
    assert_eq!(opening("[effects]\nmenu_animation = \"slide\"\n"), MenuAnimation::Slide);
    assert_eq!(opening("[effects]\nmenu_animation = \"none\"\n"), MenuAnimation::None);
    assert_eq!(
        opening("[metrics]\nmenu_fade_ms = 0\n[effects]\nmenu_animation = \"slide\"\n"),
        MenuAnimation::None,
        "a 0 ms opening is no animation"
    );
    assert!(Config::parse("[effects]\nmenu_animation = \"roll\"\n").is_err());
}

#[test]
fn effects_follow_the_interface_and_the_keys_override_them() {
    let classic = Config::parse("").unwrap().effects;
    assert_eq!(classic, EffectsConfig::default_for(Interface::Classic));
    assert!(!classic.window_animation && !classic.hover_fade, "Classic stays still");
    assert_eq!((classic.window_open_ms, classic.window_close_ms), (250, 200));
    assert_eq!(classic.window_scale, 0.95);
    assert_eq!((classic.hover_in_ms, classic.hover_out_ms), (120, 250));
    let blue = Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap().effects;
    assert_eq!(blue, classic, "Blue is still by default");
    let glass = Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap().effects;
    assert!(glass.window_animation && glass.hover_fade, "Glass moves by default");
    assert!(glass.opens() && glass.closes());
    assert_eq!(glass.hover_ms(), (120, 250));
    let on_blue = Config::parse(
        "[appearance]\ninterface = \"blue\"\n[effects]\nwindow_animation = true\nhover_fade = true\nwindow_open_ms = 400\nwindow_scale = 0.9\n",
    )
    .unwrap()
    .effects;
    assert!(on_blue.window_animation && on_blue.hover_fade);
    assert_eq!(on_blue.window_open_ms, 400);
    assert_eq!(on_blue.window_scale, 0.9);
    let off = Config::parse(
        "[appearance]\ninterface = \"glass\"\n[effects]\nhover_fade = false\nwindow_close_ms = 0\n",
    )
    .unwrap()
    .effects;
    assert_eq!(off.hover_ms(), (0, 0), "no fade: both instant");
    assert!(off.opens() && !off.closes(), "0 ms is no close animation");
}

#[test]
fn the_session_fades_under_every_interface_and_the_keys_override_it() {
    let parse = |s: &str| Config::parse(s).unwrap().effects.session_fade_ms();
    assert_eq!(parse(""), (600, 400));
    assert_eq!(parse("[appearance]\ninterface = \"blue\"\n"), (600, 400));
    assert_eq!(parse("[appearance]\ninterface = \"glass\"\n"), (600, 400));
    assert_eq!(parse("[effects]\nsession_fade_in_ms = 0\nsession_fade_out_ms = 2000\n"), (0, 2000));
    assert_eq!(
        parse("[effects]\nsession_fade = false\nsession_fade_in_ms = 900\n"),
        (0, 0),
        "off: both instant"
    );
    for bad in ["session_fade_in_ms = 2001", "session_fade_out_ms = -1"] {
        assert!(Config::parse(&format!("[effects]\n{bad}\n")).is_err(), "{bad}");
    }
}

#[test]
fn the_peek_fades_under_every_interface_unless_turned_off_or_motion_is_reduced() {
    let fade = |s: &str| Config::parse(s).unwrap().effects.peek_fade;
    assert!(fade(""));
    assert!(!fade("[effects]\npeek_fade = false\n"));
    assert!(!fade("[effects]\npeek_fade = true\nreduce_motion = true\n"));
}

#[test]
fn tooltips_fade_under_every_interface_unless_turned_off_or_motion_is_reduced() {
    let fade = |s: &str| Config::parse(s).unwrap().effects.tooltip_fade;
    assert!(fade(""));
    assert!(fade("[appearance]\ninterface = \"classic\"\n"));
    assert!(!fade("[effects]\ntooltip_fade = false\n"));
    assert!(!fade("[effects]\ntooltip_fade = true\nreduce_motion = true\n"));
}

#[test]
fn task_previews_fade_under_every_interface_unless_turned_off_or_motion_is_reduced() {
    let fade = |s: &str| Config::parse(s).unwrap().effects.preview_fade;
    assert!(fade(""));
    assert!(fade("[appearance]\ninterface = \"classic\"\n"));
    assert!(!fade("[effects]\npreview_fade = false\n"));
    assert!(!fade("[effects]\npreview_fade = true\nreduce_motion = true\n"));
}

#[test]
fn the_switcher_fades_under_every_interface_unless_turned_off_or_motion_is_reduced() {
    let fade = |s: &str| Config::parse(s).unwrap().effects.switcher_fade;
    assert!(fade(""));
    assert!(fade("[appearance]\ninterface = \"classic\"\n"));
    assert!(!fade("[effects]\nswitcher_fade = false\n"));
    assert!(!fade("[effects]\nswitcher_fade = true\nreduce_motion = true\n"));
}

#[test]
fn the_switcher_selection_glides_under_every_interface_unless_turned_off_or_motion_is_reduced() {
    let glide = |s: &str| Config::parse(s).unwrap().effects.switcher_glide;
    assert!(glide(""));
    assert!(glide("[appearance]\ninterface = \"classic\"\n"));
    assert!(!glide("[effects]\nswitcher_glide = false\n"));
    assert!(!glide("[effects]\nswitcher_glide = true\nreduce_motion = true\n"));
}

#[test]
fn windows_animate_minimizing_under_every_interface_unless_turned_off_or_motion_is_reduced() {
    let on = |s: &str| Config::parse(s).unwrap().effects.minimize_animation;
    assert!(on(""));
    assert!(on("[appearance]\ninterface = \"classic\"\n"));
    assert!(!on("[effects]\nminimize_animation = false\n"));
    assert!(!on("[effects]\nminimize_animation = true\nreduce_motion = true\n"));
}

#[test]
fn task_buttons_slide_on_glass_by_default_and_the_key_overrides_it() {
    let parse = |s: &str| Config::parse(s).unwrap().effects.taskbar_slide;
    assert!(!parse(""), "Classic stays still");
    assert!(!parse("[appearance]\ninterface = \"blue\"\n"), "so does Blue");
    assert!(parse("[appearance]\ninterface = \"glass\"\n"));
    assert!(parse("[effects]\ntaskbar_slide = true\n"));
    assert!(!parse("[appearance]\ninterface = \"glass\"\n[effects]\ntaskbar_slide = false\n"));
}

#[test]
fn task_buttons_coming_and_going_move_under_every_interface_until_a_key_stops_them() {
    let parse = |s: &str| Config::parse(s).unwrap().effects.task_button_slide;
    assert!(parse(""));
    assert!(parse("[appearance]\ninterface = \"blue\"\n"));
    assert!(parse("[appearance]\ninterface = \"glass\"\n"));
    assert!(!parse("[effects]\ntask_button_slide = false\n"));
    assert!(
        !parse("[effects]\ntask_button_slide = true\nreduce_motion = true\n"),
        "reduce motion stills them"
    );
}

#[test]
fn effects_values_out_of_range_are_errors() {
    for bad in [
        "window_open_ms = -1",
        "window_open_ms = 2001",
        "window_close_ms = 2001",
        "hover_in_ms = 2001",
        "hover_out_ms = -5",
        "window_scale = 0.79",
        "window_scale = 1.01",
        "window_scale = nan",
        "wobble = true",
    ] {
        assert!(Config::parse(&format!("[effects]\n{bad}\n")).is_err(), "{bad}");
    }
    assert!(
        Config::parse("[effects]\nwindow_scale = 0.8\nhover_in_ms = 0\nhover_out_ms = 2000\n")
            .is_ok()
    );
}

#[test]
fn desktop_switches_are_instant_by_default_and_the_animation_is_checked() {
    let cfg = Config::default();
    assert_eq!(cfg.workspace_animation.style, SwitchStyle::None);
    assert_eq!(cfg.workspace_animation.ms, 200);
    assert!(!cfg.workspace_animation.enabled(), "none is no animation");
    for style in SwitchStyle::ALL {
        let c = Config::parse(&format!("[workspaces]\nanimation = {:?}\n", style.name())).unwrap();
        assert_eq!(c.workspace_animation.style, style);
    }
    let c = Config::parse("[workspaces]\nanimation = \"fade\"\nanimation_ms = 0\n").unwrap();
    assert_eq!(c.workspace_animation.ms, 0);
    assert!(!c.workspace_animation.enabled(), "0 ms is no animation");
    let c = Config::parse("[workspaces]\nanimation = \"none\"\n").unwrap();
    assert!(!c.workspace_animation.enabled());
    let c = Config::parse("[workspaces]\nanimation_ms = 350\n").unwrap();
    assert_eq!(c.workspaces, 4);
    assert_eq!(c.workspace_animation.style, SwitchStyle::None);
    assert_eq!(c.workspace_animation.ms, 350);
    assert!(Config::parse("[workspaces]\nanimation = \"spin\"\n").is_err());
    assert!(Config::parse("[workspaces]\nanimation_ms = -1\n").is_err());
    assert!(Config::parse("[workspaces]\nanimation_ms = 2001\n").is_err());
}

#[test]
fn desktops_take_their_names_and_fall_back_to_their_numbers() {
    let c = Config::parse("[workspaces]\nnames = [\"Work\", \"\", \" Chat \"]\n").unwrap();
    let name = |n| desktop_name(&c.workspace_names, n);
    assert_eq!(name(0), "Work");
    assert_eq!(name(1), "Desktop 2", "an empty name");
    assert_eq!(name(2), "Chat", "trimmed");
    assert_eq!(name(3), "Desktop 4", "past the list");
    assert_eq!(desktop_name(&Config::default().workspace_names, 0), "Desktop 1");
    let many = format!("[workspaces]\nnames = [{}]\n", vec!["\"a\""; 17].join(", "));
    assert!(Config::parse(&many).is_err());
}

#[test]
fn the_wheel_on_the_desktop_is_off_unless_set() {
    assert!(!Config::default().wheel_on_desktop);
    let c = Config::parse("[workspaces]\nwheel_on_desktop = true\n").unwrap();
    assert!(c.wheel_on_desktop);
}

#[test]
fn the_pager_mark_defaults_to_light_and_rejects_others() {
    use reprisekit::taskbar::PagerMark;
    assert_eq!(Config::default().pager_mark, PagerMark::Light);
    let c = Config::parse("[workspaces]\npager = \"tile\"\n").unwrap();
    assert_eq!(c.pager_mark, PagerMark::Tile);
    let c = Config::parse("[workspaces]\npager = \"light\"\n").unwrap();
    assert_eq!(c.pager_mark, PagerMark::Light);
    let err = Config::parse("[workspaces]\npager = \"box\"\n").unwrap_err();
    assert!(
        err.contains("\"light\"") && err.contains("\"tile\""),
        "the error names both choices: {err}"
    );
}

#[test]
fn recent_files_default_on_and_privacy_turns_them_off() {
    assert!(Config::default().recent_files);
    assert!(!Config::parse("[privacy]\nrecent_files = false\n").unwrap().recent_files);
}

#[test]
fn the_automatic_time_zone_is_off_unless_set() {
    assert!(!Config::default().auto_time_zone);
    assert!(Config::parse("[time_zone]\nautomatic = true\n").unwrap().auto_time_zone);
}

#[test]
fn location_default_on_and_privacy_turns_it_off() {
    assert!(Config::default().location);
    assert!(!Config::parse("[privacy]\nlocation = false\n").unwrap().location);
}

#[test]
fn the_lock_keys_and_the_layout_show_on_screen_until_osd_turns_one_off() {
    assert_eq!(Config::default().osd, OsdConfig { caps_lock: true, num_lock: true, layout: true });
    let c = Config::parse("[osd]\nnum_lock = false\n").unwrap();
    assert!(c.osd.caps_lock);
    assert!(!c.osd.num_lock && c.osd.layout);
    let c = Config::parse("[osd]\nlayout = false\n").unwrap();
    assert!(c.osd.caps_lock && c.osd.num_lock && !c.osd.layout);
    assert!(Config::parse("[osd]\nscroll_lock = true\n").is_err());
}

#[test]
fn capture_border_default_on_and_privacy_turns_it_off() {
    assert!(Config::default().capture_border);
    assert!(!Config::parse("[privacy]\ncapture_border = false\n").unwrap().capture_border);
}

#[test]
fn the_remote_desktop_border_is_off_unless_its_section_turns_it_on() {
    assert!(!Config::default().remote_desktop.capture_border);
    let on = Config::parse("[remote_desktop]\ncapture_border = true\n").unwrap();
    assert!(on.remote_desktop.capture_border);
    assert!(on.capture_border, "[privacy] keeps its own default");
}

#[test]
fn the_restart_notice_is_on_by_default() {
    assert!(Config::default().restart_notice);
    assert!(!Config::parse("[updates]\nrestart_notice = false\n").unwrap().restart_notice);
    assert!(Config::parse("[updates]\nrestart = false\n").is_err());
}

#[test]
fn the_debug_overlay_is_off_and_left_out_of_captures_by_default() {
    assert_eq!(Config::default().debug, DebugConfig::default());
    assert!(!Config::default().debug.overlay);
    let d = Config::parse("[debug]\noverlay = true\noverlay_in_captures = true\n").unwrap().debug;
    assert!(d.overlay && d.overlay_in_captures);
}

#[test]
fn the_launcher_searches_files_unless_turned_off() {
    assert!(Config::default().launcher_files);
    assert!(!Config::parse("[launcher]\nsearch_files = false\n").unwrap().launcher_files);
}

#[test]
fn content_search_is_off_unless_turned_on() {
    assert!(!Config::default().launcher_contents);
    assert!(Config::parse("[launcher]\ncontents = true\n").unwrap().launcher_contents);
}

#[test]
fn the_shortcut_overlay_is_on_after_a_second_and_its_delay_is_bounded() {
    let d = Config::default().shortcut_overlay;
    assert!(d.enabled);
    assert_eq!(d.delay_ms, 1000);
    let c = Config::parse("[shortcut_overlay]\nenabled = false\ndelay_ms = 600\n").unwrap();
    assert_eq!(c.shortcut_overlay, ShortcutOverlay { enabled: false, delay_ms: 600 });
    assert!(Config::parse("[shortcut_overlay]\ndelay_ms = 50\n").is_err());
    assert!(Config::parse("[shortcut_overlay]\ndelay_ms = 6000\n").is_err());
}

#[test]
fn the_launcher_finds_open_windows_unless_turned_off() {
    assert!(Config::default().launcher_windows);
    let off = Config::parse("[launcher]\nwindows = false\n").unwrap();
    assert!(!off.launcher_windows);
    assert!(off.launcher_files, "file search keeps its default");
}

#[test]
fn the_launcher_reads_the_search_providers_order_and_those_turned_off() {
    let c = Config::default();
    assert!(c.launcher_providers.is_empty() && c.launcher_providers_off.is_empty());
    let c = Config::parse(
        "[launcher]\nproviders = [\"b.desktop\", \"a.desktop\"]\nproviders_off = [\"a.desktop\"]\n",
    )
    .unwrap();
    assert_eq!(c.launcher_providers, ["b.desktop", "a.desktop"]);
    assert_eq!(c.launcher_providers_off, ["a.desktop"]);
}

#[test]
fn script_terminal_defaults_to_stay_and_reads_close() {
    use reprisefs::program::ScriptEnd;
    assert_eq!(Config::default().script_terminal, ScriptEnd::Stay);
    let c = Config::parse("script_terminal = \"close\"\n").unwrap();
    assert_eq!(c.script_terminal, ScriptEnd::Close);
    let c = Config::parse("script_terminal = \"stay\"\n").unwrap();
    assert_eq!(c.script_terminal, ScriptEnd::Stay);
    assert!(Config::parse("script_terminal = \"open\"\n").is_err());
}

#[test]
fn script_open_defaults_to_run_and_reads_terminal() {
    use reprisefs::program::ScriptOpen;
    assert_eq!(Config::default().script_open, ScriptOpen::Run);
    let c = Config::parse("script_open = \"terminal\"\n").unwrap();
    assert_eq!(c.script_open, ScriptOpen::Terminal);
    assert!(Config::parse("script_open = \"stay\"\n").is_err());
}

#[test]
fn confirm_scripts_defaults_to_true() {
    assert!(Config::default().confirm_scripts);
    assert!(!Config::parse("confirm_scripts = false\n").unwrap().confirm_scripts);
}

#[test]
fn a_file_still_setting_desktop_extensions_loads_with_extensions_shown() {
    let c = Config::parse("desktop_extensions = \"hide\"\n").unwrap();
    assert!(!c.folders.hide_extensions);
}

#[test]
fn desktop_widgets_default_to_none_and_list_each_kind_once() {
    use reprisekit::controls::deskwidget::Kind;
    assert!(Config::default().desktop_widgets.is_empty());
    let c = Config::parse("desktop_widgets = [\"meter\", \"clock\", \"meter\"]\n").unwrap();
    assert_eq!(c.desktop_widgets, [Kind::Meter, Kind::Clock]);
    let bad = Config::parse("desktop_widgets = [\"weather\"]\n");
    assert!(bad.is_err(), "an unknown widget is refused");
}

#[test]
fn the_start_panel_keys_default_to_every_place_shut_down_and_ten_programs() {
    use reprisekit::startpanel::PowerButton;
    let c = Config::default();
    assert_eq!(c.startmenu_places, StartPlace::ALL);
    assert_eq!(c.startmenu_power, PowerButton::ShutDown);
    assert_eq!(c.startmenu_programs, 10);
    let c = Config::parse(
        "startmenu_places = [\"run\", \"documents\", \"run\"]\n\
         startmenu_power = \"lock\"\nstartmenu_programs = 0\n",
    )
    .unwrap();
    assert_eq!(c.startmenu_places, [StartPlace::Run, StartPlace::Documents]);
    assert_eq!(c.startmenu_power, PowerButton::Lock);
    assert_eq!(c.startmenu_programs, 0);
    assert!(Config::parse("startmenu_places = [\"games\"]\n").is_err());
    assert!(Config::parse("startmenu_power = \"sleep\"\n").is_err());
    assert!(Config::parse("startmenu_programs = 11\n").is_err());
}

#[test]
fn desktop_icons_defaults_on_and_is_configurable() {
    assert!(Config::default().desktop_icons);
    assert_eq!(Config::default().system_icons.len(), 4);
    assert_eq!(
        Config::parse("system_icons = [\"recycle-bin\"]\n").unwrap().system_icons,
        ["recycle-bin"]
    );
    assert!(Config::parse("system_icons = []\n").unwrap().system_icons.is_empty());
    assert_eq!(
        Config::parse(
            "system_icons = [\"my-computer\", \"my-network-places\", \"my-documents\"]\n"
        )
        .unwrap()
        .system_icons,
        ["computer", "documents"],
        "an older file's names read as the current ones"
    );
    assert!(!Config::parse("desktop_icons = false\n").unwrap().desktop_icons);
}

/// The warnings `f` logs on this thread.
fn warnings_of(f: impl FnOnce()) -> Vec<String> {
    use std::sync::{Mutex, Once};
    use std::thread::{ThreadId, current};
    static LINES: Mutex<Vec<(ThreadId, String)>> = Mutex::new(Vec::new());
    struct Capture;
    impl log::Log for Capture {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.level() <= log::Level::Warn
        }
        fn log(&self, r: &log::Record) {
            if self.enabled(r.metadata()) {
                let line = (current().id(), r.args().to_string());
                LINES.lock().unwrap().push(line);
            }
        }
        fn flush(&self) {}
    }
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        log::set_logger(&Capture).expect("no other repriseconf test sets a logger");
        log::set_max_level(log::LevelFilter::Warn);
    });
    f();
    let me = current().id();
    let mut lines = LINES.lock().unwrap();
    let mine = lines.iter().filter(|(t, _)| *t == me);
    let mine = mine.map(|(_, l)| l.clone()).collect();
    lines.retain(|(t, _)| *t != me);
    mine
}

#[test]
fn a_retired_system_icon_is_named_once_per_process() {
    let older = "system_icons = [\"my-computer\", \"my-network-places\"]\n";
    let _ = warnings_of(|| drop(Config::parse(older)));
    let again = warnings_of(|| {
        Config::parse(older).unwrap();
        Config::parse(older).unwrap();
    });
    assert_eq!(again, Vec::<String>::new(), "a later read logs nothing");
}

#[test]
fn keyboard_repeat_rate_is_0_to_255_and_delay_not_negative() {
    let rate = |v: i64| Config::parse(&format!("[keyboard]\nrepeat_rate = {v}\n"));
    assert_eq!(rate(0).unwrap().keyboard.repeat_rate, 0);
    assert_eq!(rate(255).unwrap().keyboard.repeat_rate, 255);
    for bad in [-1, 256, 2_000_000] {
        assert_eq!(
            rate(bad).unwrap_err(),
            format!("keyboard.repeat_rate must be 0 (off) to 255, got {bad}")
        );
    }
    assert!(Config::parse("[keyboard]\nrepeat_delay = -1\n").is_err());
}

#[test]
fn pointer_sections_parse_and_default() {
    let d = Config::default();
    assert_eq!(
        d.mouse,
        PointerConfig {
            speed: 0.0,
            acceleration: true,
            natural_scroll: false,
            scroll_speed: 1.0,
            middle_emulation: false,
            left_handed: false,
        }
    );
    assert_eq!(
        d.touchpad,
        TouchpadConfig {
            pointer: PointerConfig {
                speed: 0.0,
                acceleration: true,
                natural_scroll: false,
                scroll_speed: 1.0,
                middle_emulation: false,
                left_handed: false,
            },
            enabled: true,
            disable_with_mouse: false,
            click_method: ClickMethod::Default,
            tap_to_click: true,
            two_finger_scroll: true,
            two_finger_tap_right_click: true,
            disable_while_typing: true,
        }
    );
    let c = Config::parse(
        "[mouse]\nspeed = -0.5\nacceleration = false\nnatural_scroll = true\n\
         [touchpad]\nspeed = 1\ntap_to_click = false\ntwo_finger_scroll = false\n\
         disable_while_typing = false\n",
    )
    .unwrap();
    assert_eq!(c.mouse.speed, -0.5);
    assert!(!c.mouse.acceleration);
    assert!(c.mouse.natural_scroll);
    assert_eq!(c.touchpad.pointer.speed, 1.0);
    assert!(!c.touchpad.pointer.natural_scroll, "each class keeps its own direction");
    assert!(c.touchpad.pointer.acceleration);
    assert!(!c.touchpad.tap_to_click);
    assert!(!c.touchpad.two_finger_scroll);
    assert!(c.touchpad.two_finger_tap_right_click);
    assert!(!c.touchpad.disable_while_typing);
    let c = Config::parse("[touchpad]\nnatural_scroll = true\n").unwrap();
    assert!(c.touchpad.pointer.natural_scroll);
    assert!(!c.mouse.natural_scroll);
}

#[test]
fn pointer_speed_rejects_out_of_range() {
    assert!(Config::parse("[mouse]\nspeed = 1.5\n").is_err());
    assert!(Config::parse("[touchpad]\nspeed = -2\n").is_err());
}

#[test]
fn touchpad_switches_and_scrolling_parse_per_section() {
    let c = Config::parse(
        "[mouse]\nscroll_speed = 2.5\nmiddle_emulation = true\n\
         [touchpad]\nscroll_speed = 0.5\nenabled = false\ndisable_with_mouse = true\n\
         click_method = \"clickfinger\"\n",
    )
    .unwrap();
    assert_eq!(c.mouse.scroll_speed, 2.5);
    assert!(c.mouse.middle_emulation);
    assert_eq!(c.touchpad.pointer.scroll_speed, 0.5);
    assert!(!c.touchpad.pointer.middle_emulation);
    assert!(!c.touchpad.enabled);
    assert!(c.touchpad.disable_with_mouse);
    assert_eq!(c.touchpad.click_method, ClickMethod::Clickfinger);
    let areas = Config::parse("[touchpad]\nclick_method = \"areas\"\n").unwrap();
    assert_eq!(areas.touchpad.click_method, ClickMethod::Areas);
    assert!(Config::parse("[touchpad]\nclick_method = \"corners\"\n").is_err());
    let c = Config::parse("[touchpad]\nleft_handed = true\n").unwrap();
    assert!(c.touchpad.pointer.left_handed);
    assert!(!c.mouse.left_handed, "each class keeps its own buttons");
    assert!(Config::parse("[mouse]\nscroll_speed = 0\n").is_err());
    assert!(Config::parse("[touchpad]\nscroll_speed = 11\n").is_err());
}

#[test]
fn session_restore_is_on_by_default_and_reads_its_exclusions() {
    let d = Config::default();
    assert!(d.session.restore && d.session.exclude.is_empty());
    let c = Config::parse("[session]\nrestore = false\nexclude = [\"foot\", \"org.*\"]\n").unwrap();
    assert_eq!(
        c.session,
        SessionConfig {
            restore: false,
            exclude: vec!["foot".into(), "org.*".into()],
            end_processes: true,
        }
    );
    assert!(Config::parse("[session]\nrestor = true\n").is_err());
}

#[test]
fn log_off_ends_leftover_processes_unless_turned_off() {
    assert!(Config::default().session.end_processes);
    let c = Config::parse("[session]\nend_processes = false\n").unwrap();
    assert!(!c.session.end_processes);
}

#[test]
fn window_tabs_are_on_unless_the_file_turns_them_off() {
    assert!(Config::default().window_tabs);
    let c = Config::parse("[windows]\ntabs = false\n").unwrap();
    assert!(!c.window_tabs, "tabs = false turns tab groups off");
    assert!(c.remember_windows, "remember keeps its default");
}

#[test]
fn retired_keys_still_load_and_are_named() {
    let c = Config::parse(
        "renderer = \"vulkan\"\n\n[[outputs]]\nname = \"DP-1\"\ncolor_profile = \"dell.icc\"\nhdr = \"yes\"\n\n[[outputs]]\nname = \"eDP-1\"\nhdr = true\n",
    )
    .expect("retired keys parse whatever their value");
    assert_eq!(
        c.retired,
        ["renderer", "outputs.DP-1.color_profile", "outputs.DP-1.hdr", "outputs.eDP-1.hdr"]
    );
    assert!(Config::parse("terminal = \"foot\"\n").unwrap().retired.is_empty());
}

#[test]
fn a_home_path_is_absolute_or_under_home() {
    let home = Some(std::ffi::OsStr::new("/home/ann"));
    assert_eq!(home_path("~/Pictures/a.png", home), Ok(PathBuf::from("/home/ann/Pictures/a.png")));
    assert_eq!(home_path("/a.png", None), Ok(PathBuf::from("/a.png")));
    assert!(home_path("~/a.png", None).is_err());
    assert!(home_path("pics/a.png", home).is_err());
    assert!(home_path("~user/a.png", home).is_err());
}

#[test]
fn window_snapping_is_on_by_default_and_the_old_grid_keys_are_ignored() {
    let c = Config::parse("").unwrap();
    assert!(c.window_snapping.enabled, "drag snapping is on");
    assert!(c.window_snapping.picker, "the picker is on");
    assert!(c.window_snapping.layouts.is_empty(), "built-in layouts");
    let old = Config::parse(
        "[window_snapping]\nthreshold = 20\ncolumns = 2\ncolumn_weights = [1, 1]\n\
         rows = 2\nrow_weights = [1]\n\n[[outputs]]\nname = \"DP-2\"\n\
         [outputs.window_snapping]\ncolumn_weights = [1, 2, 1]\nbogus = 1\n",
    )
    .expect("the grid's keys parse and are ignored");
    assert!(old.window_snapping.enabled);
    assert!(Config::parse("[window_snapping]\nbogus = 1\n").is_err(), "a typo still fails");
}

#[test]
fn window_snapping_distance_defaults_to_the_band_and_is_bounded() {
    assert_eq!(Config::parse("").unwrap().window_snapping.distance, 30);
    let c = Config::parse("[window_snapping]\ndistance = 15\n").unwrap();
    assert_eq!(c.window_snapping.distance, 15);
    for bad in [0, 101] {
        let text = format!("[window_snapping]\ndistance = {bad}\n");
        assert!(Config::parse(&text).is_err(), "distance {bad} is refused");
    }
}

#[test]
fn the_snap_bar_is_on_by_default_and_can_be_turned_off() {
    assert!(Config::parse("").unwrap().window_snapping.bar);
    let c = Config::parse("[window_snapping]\nbar = false\n").unwrap();
    assert!(!c.window_snapping.bar);
}

#[test]
fn window_shake_is_on_under_glass_alone_unless_set() {
    let shake = |text: &str| Config::parse(text).unwrap().window_shake;
    let glass = "[appearance]\ninterface = \"glass\"\n";
    assert!(!shake(""));
    assert!(!shake("[appearance]\ninterface = \"blue\"\n"));
    assert!(shake(glass));
    assert!(shake(&format!("{glass}[windows]\nshake = \"auto\"\n")));
    assert!(!shake(&format!("{glass}[windows]\nshake = false\n")));
    assert!(shake("[windows]\nshake = true\n"));
    let bad = Config::parse("[windows]\nshake = \"yes\"\n").unwrap_err();
    assert!(bad.contains("[windows] shake"), "{bad}");
}

#[test]
fn title_double_click_maximizes_by_default_and_takes_each_value() {
    assert_eq!(Config::default().title_double_click, TitleDoubleClick::Maximize);
    for (word, want) in [
        ("maximize", TitleDoubleClick::Maximize),
        ("shade", TitleDoubleClick::Shade),
        ("minimize", TitleDoubleClick::Minimize),
        ("none", TitleDoubleClick::None),
    ] {
        let c = Config::parse(&format!("[windows]\ntitle_double_click = \"{word}\"\n")).unwrap();
        assert_eq!(c.title_double_click, want, "{word}");
    }
    let bad = Config::parse("[windows]\ntitle_double_click = \"roll\"\n").unwrap_err();
    assert!(bad.contains("title_double_click"), "{bad}");
}

#[test]
fn dim_inactive_is_off_by_default_and_takes_0_to_40() {
    assert_eq!(Config::default().dim_inactive, 0);
    let c = Config::parse("[windows]\ndim_inactive = 40\n").unwrap();
    assert_eq!(c.dim_inactive, 40);
    for bad in ["41", "-1"] {
        let e = Config::parse(&format!("[windows]\ndim_inactive = {bad}\n")).unwrap_err();
        assert!(e.contains("dim_inactive"), "{e}");
    }
}

#[test]
fn hidden_frame_rate_is_30_by_default_and_takes_0_to_240() {
    assert_eq!(Config::default().hidden_frame_rate, 30);
    for ok in [0, 240] {
        let c = Config::parse(&format!("[windows]\nhidden_frame_rate = {ok}\n")).unwrap();
        assert_eq!(c.hidden_frame_rate, ok);
    }
    for bad in ["241", "-1"] {
        let e = Config::parse(&format!("[windows]\nhidden_frame_rate = {bad}\n")).unwrap_err();
        assert!(e.contains("hidden_frame_rate"), "{e}");
    }
}

#[test]
fn the_snap_layout_picker_reads_its_switch_and_layouts() {
    let c = Config::parse("[window_snapping]\npicker = false\nlayouts = [\"1|1\", \"3|1:2\"]\n")
        .unwrap();
    assert!(!c.window_snapping.picker);
    assert_eq!(c.window_snapping.layouts.len(), 2);
    assert_eq!(c.window_snapping.layouts[1].bands, vec![(3.0, 1), (1.0, 2)]);
    let bad = Config::parse("[window_snapping]\nlayouts = [\"1|x\"]\n").unwrap_err();
    assert!(bad.contains("window_snapping: layouts"), "{bad}");
    let seven = ["\"1\""; 7].join(", ");
    let many = format!("[window_snapping]\nlayouts = [{seven}]\n");
    assert!(Config::parse(&many).is_err());
}

#[test]
fn a_bad_key_in_a_table_drops_that_key_alone() {
    let text = "[taskbar]\nposition = \"botom\"\nauto_hide = true\nside_width = 300\n";
    assert!(Config::parse(text).is_err());
    let (c, dropped) = Config::parse_lenient(text).unwrap();
    let keys: Vec<&str> = dropped.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["taskbar.position"]);
    assert!(c.taskbar.auto_hide, "auto_hide survives its neighbour's typo");
    assert_eq!(c.taskbar.side_width, 300);
    assert_eq!(c.taskbar.position, reprisekit::taskbar::Edge::Bottom);
}

#[test]
fn a_bad_key_on_reload_keeps_its_running_value() {
    let good = "terminal = \"foot\"\n[taskbar]\nposition = \"top\"\nside_width = 300\n";
    let (c, dropped, base) =
        super::lenient_over(good, &toml::Table::new(), Config::from_file).unwrap();
    assert!(dropped.is_empty());
    assert_eq!(c.taskbar.position, reprisekit::taskbar::Edge::Top);
    let bad = "terminal = 5\n[taskbar]\nposition = \"botom\"\nauto_hide = true\n";
    let (c, dropped, _) = super::lenient_over(bad, &base, Config::from_file).unwrap();
    let keys: Vec<&str> = dropped.iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, ["taskbar.position", "terminal"]);
    assert_eq!(c.taskbar.position, reprisekit::taskbar::Edge::Top, "position stays top");
    assert_eq!(c.terminal, "foot", "terminal stays foot");
    assert!(c.taskbar.auto_hide, "the good key in the file applies");
    assert_eq!(
        c.taskbar.side_width,
        Config::default().taskbar.side_width,
        "a key gone from the file takes its default"
    );
}

#[test]
fn a_bad_tablet_entry_drops_that_entry_alone() {
    let text = "[[tablets]]\nname = \"Pen A\"\noutput = \"DP-1\"\n\
                [[tablets]]\nname = \"Pen B\"\nkeep_aspect = \"yes\"\n\
                [[tablets]]\nname = \"Pen C\"\nkeep_aspect = true\n";
    let (c, dropped) = Config::parse_lenient(text).unwrap();
    let keys: Vec<&str> = dropped.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["tablets[1]"]);
    let names: Vec<&str> = c.tablets.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Pen A", "Pen C"]);
    let only_bad = "[[tablets]]\nname = \"Pen B\"\nkeep_aspect = \"yes\"\n";
    let (c, dropped) = Config::parse_lenient(only_bad).unwrap();
    assert_eq!(dropped[0].0, "tablets", "with no entry left the array goes whole");
    assert!(c.tablets.is_empty());
}

#[test]
fn a_bad_array_entry_on_reload_takes_back_its_running_entry_alone() {
    let good = "[[tablets]]\nname = \"Pen A\"\n\
                [[tablets]]\nname = \"Pen B\"\nkeep_aspect = true\n";
    let (_, _, base) = super::lenient_over(good, &toml::Table::new(), Config::from_file).unwrap();
    let text = "[[tablets]]\nname = \"Pen A\"\noutput = \"DP-1\"\n\
                [[tablets]]\nname = \"Pen B\"\nkeep_aspect = \"yes\"\n\
                [[tablets]]\nname = \"Pen C\"\nkeep_aspect = \"no\"\n";
    let (c, dropped, _) = super::lenient_over(text, &base, Config::from_file).unwrap();
    let tablets: Vec<(&str, Option<&str>, bool)> =
        (c.tablets.iter()).map(|t| (t.name.as_str(), t.output.as_deref(), t.keep_aspect)).collect();
    assert_eq!(
        tablets,
        [("Pen A", Some("DP-1"), false), ("Pen B", None, true)],
        "Pen A takes its edit, Pen B its running entry, Pen C has none"
    );
    let kept: Vec<(&str, bool)> = dropped.iter().map(|d| (d.key.as_str(), d.kept)).collect();
    assert_eq!(kept, [("tablets[1]", true), ("tablets[2]", false)]);
}

#[test]
fn a_bad_output_entry_on_reload_keeps_the_other_outputs_edits() {
    let good = "[[outputs]]\nname = \"DP-1\"\nscale = 1.0\n\
                [[outputs]]\nname = \"HDMI-A-1\"\nscale = 1.5\n";
    let (_, _, base) = super::lenient_over(good, &toml::Table::new(), Config::from_file).unwrap();
    let text = "[[outputs]]\nname = \"HDMI-A-1\"\nscale = \"big\"\n\
                [[outputs]]\nname = \"DP-1\"\nscale = 2.0\n";
    let (c, dropped, _) = super::lenient_over(text, &base, Config::from_file).unwrap();
    let outputs: Vec<(&str, f32)> =
        (c.outputs.iter()).map(|o| (o.name.as_str(), o.scale.unwrap())).collect();
    assert_eq!(outputs, [("HDMI-A-1", 1.5), ("DP-1", 2.0)]);
    assert!(dropped[0].kept, "outputs[0] kept its running entry");
}

#[test]
fn a_restored_key_that_fails_against_the_new_file_takes_its_default_alone() {
    let good = "terminal = \"foot\"\n[night_light]\nfrom = \"22:00\"\nto = \"06:00\"\n";
    let (_, _, base) = super::lenient_over(good, &toml::Table::new(), Config::from_file).unwrap();
    let bad = "terminal = 5\n[night_light]\nfrom = \"x\"\nto = \"22:00\"\n";
    let (c, dropped, _) = super::lenient_over(bad, &base, Config::from_file).unwrap();
    let keys: Vec<&str> = dropped.iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, ["night_light.from", "terminal"]);
    assert_eq!(c.terminal, "foot", "terminal keeps its running value");
    assert_eq!(c.night_light.from, NightLightConfig::default().from);
    assert_eq!(c.night_light.to, 22 * 60);
    let kept: Vec<bool> = dropped.iter().map(|d| d.kept).collect();
    assert_eq!(
        kept,
        [false, true],
        "night_light.from takes its default, terminal its running value"
    );
}

#[test]
fn a_colour_scheme_is_read_with_its_interface_and_dropped_alone() {
    let read = |text: &str| Config::parse_lenient(text).unwrap();
    let (c, dropped) = read("[appearance]\ninterface = \"blue\"\ncolor_scheme = \"Brick\"\n");
    assert_eq!(c.interface, Interface::Blue, "the interface stays");
    assert_eq!(c.blue_variant, reprisekit::blue::Variant::Blue);
    assert_eq!(
        dropped,
        [(
            "appearance.color_scheme".to_string(),
            "[appearance] color_scheme = \"Brick\" is not a Blue scheme".to_string()
        )]
    );
    let (c, dropped) = read("[appearance]\ninterface = \"blue\"\ncolor_scheme = \"Olive Green\"\n");
    assert_eq!(c.blue_variant, reprisekit::blue::Variant::Olive);
    assert_eq!(dropped, []);
    let (c, dropped) = read("[appearance]\ninterface = \"Glass\"\ncolor_scheme = \"Brick\"\n");
    assert_eq!(c.interface, Interface::Classic);
    assert_eq!(c.theme.colors, reprisekit::schemes::scheme("Brick").unwrap());
    assert_eq!(
        dropped,
        [(
            "appearance.interface".to_string(),
            "[appearance] interface = \"Glass\" is not classic, blue or glass".to_string()
        )],
        "a scheme beside a bad interface is read under Classic"
    );
}

#[test]
fn partner_keys_are_tried_together_and_dropped_together() {
    let dropped_keys = |text: &str| {
        let (c, dropped) = Config::parse_lenient(text).unwrap();
        let mut keys: Vec<String> = dropped.into_iter().map(|(k, _)| k).collect();
        keys.sort();
        (c, keys)
    };
    let (c, keys) = dropped_keys(
        "[night_light]\nenabled = true\nfrom = \"08:00\"\nto = \"08:00\"\ntemperature = 1\n",
    );
    assert_eq!(keys, ["night_light.from", "night_light.temperature", "night_light.to"]);
    assert!(c.night_light.enabled, "the rest of the table stays");
    assert_eq!(
        (c.night_light.from, c.night_light.to),
        (21 * 60, 7 * 60),
        "the pair takes its defaults together"
    );

    let (c, keys) = dropped_keys(
        "[appearance]\ninterface = \"glass\"\n[glass]\nintensity = 50\ndark_from = \"08:00\"\ndark_to = \"08:00\"\n",
    );
    assert_eq!(keys, ["glass.dark_from", "glass.dark_to"]);
    assert_eq!(c.glass.intensity, 50, "equal dark hours keep the rest of [glass]");

    let (c, keys) = dropped_keys(
        "[appearance]\ndark_from = \"07:00\"\ndark_to = \"19:00\"\n[glass]\nintensity = 150\n",
    );
    assert_eq!(keys, ["glass.intensity"]);
    assert_eq!(
        (c.mode.from, c.mode.to),
        (7 * 60, 19 * 60),
        "dark_from is checked against the file's dark_to, not the default"
    );
}

#[test]
fn lock_media_is_title_controls_or_off() {
    assert_eq!(Config::default().lock.media, LockMedia::Title);
    for m in LockMedia::ALL {
        let c = Config::parse(&format!("[lock]\nmedia = \"{}\"\n", m.name())).unwrap();
        assert_eq!(c.lock.media, m);
    }
    for bad in ["\"none\"", "\"Title\"", "false", "1"] {
        let (c, _) = Config::parse_lenient(&format!("[lock]\nmedia = {bad}\n")).unwrap();
        assert_eq!(c.lock.media, LockMedia::Off, "media = {bad} reads as off");
    }
}

#[test]
fn lock_away_device_takes_an_address_or_a_path() {
    let d = Config::default().lock;
    assert_eq!((d.away_device.as_str(), d.away_after_s), ("", 30));
    let c =
        Config::parse("[lock]\naway_device = \" aa:bb:cc:dd:ee:0f \"\naway_after_s = 0\n").unwrap();
    assert_eq!(c.lock.away_device, "AA:BB:CC:DD:EE:0F");
    assert_eq!(c.lock.away_after_s, 0);
    let path = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_0F";
    let c = Config::parse(&format!("[lock]\naway_device = \"{path}\"\n")).unwrap();
    assert_eq!(c.lock.away_device, path);
    for bad in ["phone", "AA:BB:CC:DD:EE", "AA:BB:CC:DD:EE:GG", "/org//bluez", "/org/blu-ez"] {
        assert!(
            Config::parse(&format!("[lock]\naway_device = \"{bad}\"\n")).is_err(),
            "{bad} is refused"
        );
    }
    assert!(Config::parse("[lock]\naway_after_s = -1\n").is_err());
}

#[test]
fn the_logon_animation_is_on_under_every_interface_and_reads_off() {
    for interface in ["classic", "blue", "glass"] {
        let text = format!("[appearance]\ninterface = \"{interface}\"\n");
        assert!(Config::parse(&text).unwrap().effects.logon_animation, "{interface}");
    }
    let off = Config::parse("[effects]\nlogon_animation = false\n").unwrap();
    assert!(!off.effects.logon_animation);
}

#[test]
fn reduce_motion_turns_every_motion_off_whatever_its_own_key_says() {
    let text = "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n\
                window_animation = true\nhover_fade = true\ntaskbar_slide = true\n\
                taskbar_hide_ms = 300\nmenu_animation = \"slide\"\nsession_fade = true\n\
                logon_animation = true\n[workspaces]\nanimation = \"slide\"\nanimation_ms = 300\n";
    let c = Config::parse(text).unwrap();
    let fx = c.effects;
    assert!(fx.reduce_motion);
    assert!(!fx.opens() && !fx.closes(), "windows open and close at once");
    assert_eq!(fx.hover_ms(), (0, 0), "highlights light at once");
    assert!(!fx.taskbar_slide);
    assert_eq!(fx.taskbar_hide_ms, 0);
    assert_eq!(fx.menu_animation, MenuAnimation::None);
    assert_eq!(fx.session_fade_ms(), (0, 0));
    assert!(!fx.logon_animation, "the lock follows it");
    assert!(!c.workspace_animation.enabled());
    assert_eq!(c.workspace_animation.ms, 0, "a lifted swipe lands at once");
    assert_eq!(fx.motion_ms(350), 0);
}

#[test]
fn reduce_motion_is_off_by_default_and_leaves_the_motion_keys_alone() {
    let text = "[appearance]\ninterface = \"glass\"\n[effects]\nmenu_animation = \"slide\"\n\
                [workspaces]\nanimation = \"fade\"\n";
    let c = Config::parse(text).unwrap();
    assert!(!c.effects.reduce_motion);
    assert!(c.effects.opens() && c.effects.taskbar_slide && c.effects.logon_animation);
    assert_eq!(c.effects.menu_animation, MenuAnimation::Slide);
    assert!(c.workspace_animation.enabled());
    assert_eq!(c.effects.motion_ms(350), 350);
    let off = Config::parse("[effects]\nreduce_motion = false\n").unwrap();
    assert_eq!(off, Config::parse("").unwrap());
}

#[test]
fn folders_open_in_place_by_double_click_with_hidden_files_left_out_and_extensions_shown() {
    assert_eq!(
        Config::default().folders,
        FoldersConfig {
            new_window: false,
            single_click: false,
            show_hidden: false,
            hide_extensions: false,
            tips: true,
        }
    );
    let c = Config::parse("[folders]\nsingle_click = true\nshow_hidden = true\ntips = false\n")
        .unwrap();
    assert!(c.folders.single_click && c.folders.show_hidden && !c.folders.tips);
    assert!(!c.folders.new_window);
    let hide = Config::parse("[folders]\nhide_extensions = true\n").unwrap();
    assert!(hide.folders.hide_extensions);
}

#[test]
fn the_default_glass_bar_keeps_the_clock_on_two_lines_at_every_text_size() {
    for pct in [100, 125, 150, 175, 200] {
        let t = Config::parse(&format!(
            "[appearance]\ninterface = \"glass\"\n[accessibility]\ntext_size = {pct}\n"
        ))
        .unwrap()
        .theme;
        let h = t.metrics.taskbar_height;
        assert!(
            t.taskbar_shape().clock_baselines(h).is_some(),
            "{pct}%: a {h} px bar holds the time over the date"
        );
    }
    let set = |pct: u32| {
        Config::parse(&format!(
            "[appearance]\ninterface = \"glass\"\n[accessibility]\ntext_size = {pct}\n\
             [metrics]\ntaskbar_height = 28\n"
        ))
        .unwrap()
        .theme
    };
    let grow = set(200).line_growth();
    assert_eq!(set(200).metrics.taskbar_height, 28 + grow, "a set height grows one line");
}

#[test]
fn a_taskbar_height_set_to_the_looks_own_keeps_the_looks_own_bar() {
    let bar = |extra: &str| {
        Config::parse(&format!("[accessibility]\ntext_size = 150\n{extra}"))
            .unwrap()
            .theme
            .metrics
            .taskbar_height
    };
    for i in [Interface::Blue, Interface::Glass] {
        let own = reprisekit::interfaces::theme_for(i).metrics.taskbar_height;
        let at = format!("[appearance]\ninterface = \"{}\"\n", i.name());
        assert_eq!(
            bar(&format!("{at}[metrics]\ntaskbar_height = {own}\n")),
            bar(&at),
            "{i:?}: {own} px is the look's own bar"
        );
        assert_eq!(
            bar(&format!("{at}[taskbar]\nsmall_icons = true\n[metrics]\ntaskbar_height = {own}\n")),
            bar(&format!("{at}[taskbar]\nsmall_icons = true\n")),
            "{i:?}: the look's own height keeps its small bar"
        );
    }
    assert!(super::own_taskbar(None, 30));
    assert!(super::own_taskbar(Some(30), 30));
    assert!(!super::own_taskbar(Some(32), 30));
}

#[test]
fn taskbar_rows_are_one_or_more() {
    assert_eq!(Config::default().taskbar.rows, 1);
    let c = Config::parse("[taskbar]\nrows = 3\n").unwrap();
    assert_eq!(c.taskbar.rows, 3);
    assert!(Config::parse("[taskbar]\nrows = 0\n").is_err(), "no bar of no rows");
}
