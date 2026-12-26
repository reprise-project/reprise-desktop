use super::parse::{home_path, wallpaper_image};
use super::*;
use reprisekit::theme::Color;
use std::path::{Path, PathBuf};

mod appearance;
mod outputs;

/// Every `key = value` line of config.example.toml, commented out or not, as (`section.key`, the
/// value, a file of that line alone). Entries of lists and tables of other readers are left out.
pub(crate) fn example_lines() -> Vec<(String, &'static str, String)> {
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
        let word = |k: &str| k.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'));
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
const SAMPLES: [&str; 21] = [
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
    "idle.screen_off_after",
    "idle.suspend_after",
    "display.gpu",
    "workspaces.names",
    "accessibility.high_contrast_scheme",
    "accessibility.high_contrast_restore",
    "accessibility.high_contrast_restore_scheme",
    "session.exclude",
    "window_snapping.layouts",
];

/// `line` in a file of its own under `[section]`; `section` "" is the top of the file.
fn file(section: &str, line: &str) -> String {
    if section.is_empty() { format!("{line}\n") } else { format!("[{section}]\n{line}\n") }
}

/// The first field that `text` changes in `Config`'s Debug form.
fn changed(text: &str) -> String {
    let all = |c: Config| format!("{c:#?}");
    let (was, is) = (all(Config::default()), all(Config::parse(text).unwrap()));
    let same = was.lines().zip(is.lines()).take_while(|(a, b)| a == b).count();
    let fields = was.lines().take(same + 1).filter_map(|l| l.trim().split_once(':'));
    fields.last().unwrap().0.into()
}

/// What the name of the field that `key` changes first contains.
fn field_of(key: &str) -> &str {
    match key {
        "search_files" => "launcher_files",
        "automatic" => "auto_time_zone",
        "notification_style" => "notification",
        "reduce_motion" | "animation_ms" => "ms",
        "text_size" => "caption_height",
        "count" => "workspaces",
        "animation" => "style",
        "name" => "kind",
        "color" => "r",
        key => key,
    }
}

#[test]
fn every_line_of_the_example_is_a_default_and_every_switch_works() {
    let looks = [Interface::Classic, Interface::Glass].map(|i| {
        let head = format!("[appearance]\ninterface = \"{}\"\n", i.name());
        let default = Config::parse(&head).unwrap();
        (head, default)
    });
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
        // Under Classic a switch that is on under Glass is off already: the line itself turns it.
        let turned = line.replacen(value, other, 1);
        let field = field_of(key.rsplit('.').next().unwrap());
        let changed = [changed(&turned), changed(&line)];
        assert!(changed.iter().any(|c| c.contains(field)), "{turned} changes {changed:?}");
    }
}

#[test]
fn every_section_is_a_table_and_one_lets_an_unknown_key_through() {
    for (key, ..) in example_lines() {
        let section = key.rsplit_once('.').map_or("", |(section, _)| section);
        let unknown = Config::parse(&file(section, "nope = 1"));
        assert_eq!(unknown.is_ok(), section == "recording", "[{section}] nope = 1");
        if !section.is_empty() {
            assert!(Config::parse(&format!("{section} = []\n")).is_err(), "{section} = []");
        }
    }
}

/// A section, a line that is not the default there, and values the key refuses.
#[rustfmt::skip]
const KEYS: &[(&str, &str, &[&str])] = &[
    ("", "script_terminal = 'close'", &["'open'"]),
    ("", "script_open = 'terminal'", &["'stay'"]),
    ("", "desktop_widgets = ['meter']", &["['weather']"]),
    ("", "startmenu_places = ['run']", &["['games']"]),
    ("", "startmenu_power = 'lock'", &["'sleep'"]),
    ("", "startmenu_programs = 0", &["11", "-1"]),
    ("", "startmenu_style = 'blue'", &["'round'"]),
    ("fonts", "size_px = 72", &["5", "60000"]),
    ("fonts", "subpixel = 'rgb'", &["'vrgb'"]),
    ("fonts", "contrast = 'strong'", &["'bold'"]),
    ("metrics", "frame_width = 6", &["-1", "10001"]),
    ("metrics", "taskbar_height = 40", &["21"]),
    ("icons", "theme = 'Adwaita'", &["1"]),
    ("cursor", "theme = 'Adwaita'", &["1"]),
    ("cursor", "size = 256", &["257", "-1"]),
    ("toolkits", "gtk_theme = 'Adwaita'", &["1"]),
    ("toolkits", "qt_platform_theme = 'kde'", &["1"]),
    ("toolkits", "font_smoothing = 'subpixel'", &["'lcd'"]),
    ("wallpaper", "position = 'tile'", &["'tiled'"]),
    ("wallpaper", "slideshow = '/srv/pics'", &["1"]),
    ("wallpaper", "interval = 1", &["0", "1441"]),
    ("wallpaper", "water = 'Lively'", &["'storm'"]),
    ("wallpaper", "water_rate = 144", &["29", "241", "'fast'", "60.5"]),
    ("glass", "color = '#102030'", &["'mauve-ish'"]),
    ("glass", "intensity = 80", &["101"]),
    ("glass", "blur = 5", &["0", "6"]),
    ("glass", "blur_rate = 0", &["-1"]),
    ("glass", "orb_glow = 50", &["-1", "101"]),
    ("glass", "material = 'smoked'", &["'glassy'"]),
    ("glass", "frame = 'square'", &["'round'"]),
    ("glass", "style = 'onyx'", &["'marble'"]),
    ("glass", "onyx_menu = 'dark'", &["'grey'"]),
    ("glass", "notification_style = 'halo'", &["'bubble'"]),
    ("taskbar", "position = 'top'", &["'middle'"]),
    ("taskbar", "buttons = 'never'", &["'sometimes'", "true"]),
    ("taskbar", "attention_flash = 3600", &["-1", "3601"]),
    ("taskbar", "side_width = 5000", &["-1", "2147483648", "'wide'"]),
    ("taskbar", "rows = 3", &["0"]),
    ("keyboard", "model = 'pc105'", &["1"]),
    ("keyboard", "layout = 'hu'", &["1"]),
    ("keyboard", "variant = 'dvorak'", &["1"]),
    ("keyboard", "options = 'caps:none'", &["1"]),
    ("keyboard", "repeat_rate = 255", &["-1", "256", "2_000_000"]),
    ("keyboard", "repeat_delay = 0", &["-1"]),
    ("shortcut_overlay", "delay_ms = 600", &["199", "5001"]),
    ("mouse", "speed = -0.5", &["1.5", "-2"]),
    ("mouse", "scroll_speed = 2.5", &["0", "11"]),
    ("touchpad", "speed = 1", &["1.5", "-2"]),
    ("touchpad", "scroll_speed = 0.5", &["0", "11"]),
    ("touchpad", "click_method = 'areas'", &["'corners'"]),
    ("gestures", "fingers = 4", &["2", "5"]),
    ("gestures", "distance = 600", &["99", "2001"]),
    ("gestures", "commit_at = 50", &["4", "96"]),
    ("gestures", "flick_speed = 800", &["-1", "49", "5001"]),
    ("power", "standby = 's'", &["1"]),
    ("power", "poweroff = 's'", &["1"]),
    ("power", "reboot = 's'", &["1"]),
    ("power", "hibernate = 's'", &["1"]),
    ("power", "lid_close = 'screen_off'", &["'bogus'"]),
    ("power", "power_button = 'nothing'", &["'bogus'"]),
    ("power", "sleep_button = 'hibernate'", &["'bogus'"]),
    ("power", "battery_low = 20", &["-1", "101"]),
    ("power", "battery_critical = 5", &["-1", "101"]),
    ("power", "critical_action = 'turnoff'", &["'ask'", "'lock'", "'screen_off'"]),
    ("power", "locker = 'swaylock -f'", &["1"]),
    ("idle", "lock_after = 10", &["-1", "4294967296"]),
    ("idle", "screen_off_after = 0", &["-1"]),
    ("idle", "blank_after = 10", &["-1"]),
    ("idle", "suspend_after = 10", &["-1"]),
    ("idle", "lock_fade = 3", &["-1"]),
    ("lock", "away_device = '/org/bluez/hci0/dev_AA'", &["'phone'", "'AA:BB:CC:DD:EE'", "'AA:BB:CC:DD:EE:GG'", "'/org//bluez'", "'/org/blu-ez'"]),
    ("lock", "away_after_s = 0", &["-1"]),
    ("screensaver", "name = 'mystify'", &["'toasters'"]),
    ("screensaver", "speed = 9", &["0", "11"]),
    ("screensaver", "stars = 60", &["0"]),
    ("screensaver", "shapes = 3", &["0"]),
    ("screensaver", "photo_seconds = 20", &["0"]),
    ("screensaver", "folder = '/srv/pics'", &["1"]),
    ("display", "gpu = '/dev/dri/card1'", &["'card1'", "''"]),
    ("screenshot", "screen = 'pointer'", &["'focused'"]),
    ("screenshot", "format = 'jxl'", &["'webp'"]),
    ("screenshot", "png_compression = 'best'", &["'max'"]),
    ("screenshot", "jpg_quality = 75", &["0", "101"]),
    ("screenshot", "jxl_quality = 1", &["0", "101"]),
    ("screenshot", "jxl_effort = 3", &["0", "10"]),
    ("recording", "codec = 'av1'", &["'vp9'"]),
    ("recording", "encoder = 'nvenc'", &["'none'"]),
    ("recording", "rate = 'average'", &["'best'"]),
    ("recording", "quality = 100", &["0", "101"]),
    ("recording", "bitrate = 500", &["499", "100_001"]),
    ("recording", "frame_rate = 240", &["-1", "241"]),
    ("recording", "keyframe_interval = 60", &["0", "61"]),
    ("recording", "audio_codec = 'flac'", &["'mp3'"]),
    ("recording", "audio_bitrate = 32", &["31", "513"]),
    ("recording", "flac_compression = 12", &["-1", "13"]),
    ("previews", "fps = 60", &["0", "61", "12.5"]),
    ("switcher", "style = 'thumbnails'", &["'cards'"]),
    ("switcher", "size = 'huge'", &["'giant'"]),
    ("overview", "hot_corner = 'top-left'", &["'middle'"]),
    ("clipboard", "terminal_apps = ['st']", &["'st'"]),
    ("clipboard", "trusted_apps = ['me.proton.Pass']", &["'me.proton.Pass'"]),
    ("sounds", "theme = 'ocean'", &["''", "'../x'", "'.x'"]),
    ("sounds", "on_connect = 'keep'", &["'always'"]),
    ("drives", "on_insert = 'nothing'", &["'none'"]),
    ("remote_desktop", "port = 3390", &["0", "70000"]),
    ("remote_desktop", "quality = 'sharp'", &["'ultra'"]),
    ("remote_desktop", "frame_rate = 144", &["45", "240"]),
    ("remote_desktop", "encoder = 'none'", &["'quicksync'"]),
    ("remote_desktop", "max_viewers = 16", &["-1", "0", "17", "'2'"]),
    ("remote_desktop", "lock_grace_s = 60", &["-1", "61", "'10'"]),
    ("remote_desktop", "laptop_screen = 'show'", &["'x'"]),
    ("remote_desktop", "second_client = 'replace'", &["'swap'"]),
    ("launcher", "providers = ['b.desktop']", &["'b.desktop'"]),
    ("launcher", "providers_off = ['a.desktop']", &["'a.desktop'"]),
    ("night_light", "temperature = 3400", &["999", "6501"]),
    ("night_light", "schedule = 'fixed'", &["'moon'"]),
    ("night_light", "from = '20:30'", &["'25:00'", "'07:00'"]),
    ("night_light", "to = '6:05'", &["'7'", "'21:00'"]),
    ("workspaces", "count = 16", &["0", "17"]),
    ("workspaces", "animation = 'fade'", &["'spin'"]),
    ("workspaces", "animation_ms = 2000", &["-1", "2001"]),
    ("workspaces", "pager = 'tile'", &["'box'"]),
    ("effects", "window_open_ms = 2000", &["-1", "2001"]),
    ("effects", "window_close_ms = 0", &["-1", "2001"]),
    ("effects", "window_scale = 0.8", &["0.79", "1.01", "nan"]),
    ("effects", "hover_in_ms = 0", &["-1", "2001"]),
    ("effects", "hover_out_ms = 2000", &["-1", "2001"]),
    ("effects", "taskbar_hide_ms = 0", &["-1", "2001"]),
    ("effects", "session_fade_in_ms = 0", &["-1", "2001"]),
    ("effects", "session_fade_out_ms = 2000", &["-1", "2001"]),
    ("effects", "menu_animation = 'slide'", &["'roll'"]),
    ("accessibility", "slow_keys_delay = 0.3", &["0.2", "2.5"]),
    ("accessibility", "bounce_keys_delay = 0.1", &["0.05", "2.5"]),
    ("accessibility", "mouse_keys_speed = 800", &["49", "2001"]),
    ("accessibility", "mouse_keys_acceleration = 0.5", &["-1.0", "6.0"]),
    ("accessibility", "text_size = 150", &["75", "140", "225"]),
    ("accessibility", "visual_bell = 'screen'", &["'flash'"]),
    ("accessibility", "color_filter = 'tritanopia'", &["'sepia'"]),
    ("accessibility", "color_filter_intensity = 40", &["-1", "101"]),
    ("accessibility", "magnifier_follow = 'pointer'", &["'caret'"]),
    ("accessibility", "high_contrast_scheme = 'High Contrast White'", &["'Brick'"]),
    ("accessibility", "high_contrast_restore = 'blue'", &["'aqua'"]),
    ("windows", "title_double_click = 'shade'", &["'roll'"]),
    ("windows", "dim_inactive = 40", &["-1", "41"]),
    ("windows", "hidden_frame_rate = 240", &["-1", "241"]),
    ("window_snapping", "distance = 15", &["0", "101"]),
];

#[test]
fn every_key_sets_its_own_field_and_refuses_what_it_does_not_take() {
    for (section, line, refused) in KEYS {
        let key = line.split(" = ").next().unwrap();
        let changed = changed(&file(section, line));
        assert!(changed.contains(field_of(key)), "[{section}] {line} changes {changed}");
        for bad in *refused {
            let e = Config::parse(&file(section, &format!("{key} = {bad}"))).err();
            assert!(e.is_some_and(|e| e.contains(key)), "[{section}] {key} = {bad}");
        }
    }
}

#[test]
fn a_person_without_a_config_file_is_protected() {
    let c = Config::parse("").unwrap();
    assert!(c.power.lock_on_sleep);
    assert_eq!(c.idle.lock_after, 600);
    assert!(c.confirm_scripts);
    assert!(c.clipboard.trusted_apps.is_empty());
    assert!(!c.screenshot.record_microphone);
    assert!(!c.bluetooth.receive_files);
    assert!(c.capture_border);
    let remote = c.remote_desktop;
    assert!(remote.lock_on_leave && !remote.allow_256_bit_key_exchange);
    assert_eq!(remote.laptop_screen, crate::remote::LaptopScreen::Lock);
}

#[test]
fn tables_other_programs_read_parse() {
    assert!(Config::parse("[portal]\nshortcuts_denied = [\"com.example.App\"]\n").is_ok());
    assert!(Config::parse("[remote_desktop]\nport = 3390\n").is_ok());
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
fn the_battery_has_times_of_its_own_until_the_file_sets_one() {
    // Screen off and suspend, plugged in and on battery.
    for (text, plugged_in, on_battery) in [
        ("", (900, 0), (300, 1200)),
        ("[idle]\nlock_after = 60\n[idle.battery]\nlock_after = 30\n", (900, 0), (300, 1200)),
        ("[idle]\nscreen_off_after = 100\n", (100, 0), (100, 1200)),
        ("[idle]\nscreen_off_after = 0\nsuspend_after = 0\n", (0, 0), (0, 0)),
        ("[idle]\nsuspend_after = 1800\n", (900, 1800), (300, 1800)),
        ("[idle.battery]\nscreen_off_after = 0\nsuspend_after = 0\n", (900, 0), (0, 0)),
        ("[idle]\nscreen_off_after = 100\n[idle.battery]\nsuspend_after = 5\n", (100, 0), (100, 5)),
    ] {
        let c = Config::parse(text).unwrap();
        let times = |on_battery| {
            let i = c.idle_for(on_battery);
            (i.screen_off_after, i.suspend_after)
        };
        assert_eq!((times(false), times(true)), (plugged_in, on_battery), "{text}");
    }
    let c = Config::parse("[idle]\nblank_after = 7\n[idle.battery]\nlock_after = 30\n").unwrap();
    let i = c.idle_for(true);
    assert_eq!((i.lock_after, i.blank_after), (30, 7));
    assert!(Config::parse("[idle.battery]\nsuspend_after = -1\n").is_err());
    assert!(Config::parse("[idle.battery]\nbogus = 1\n").is_err());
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
    assert!(!n.shows_balloons("Discord"));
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
fn a_menu_opening_of_0_ms_is_no_animation() {
    let c = Config::parse("[metrics]\nmenu_fade_ms = 0\n[effects]\nmenu_animation = \"slide\"\n");
    assert_eq!(c.unwrap().menu_opening(), MenuAnimation::None);
}

#[test]
fn effects_follow_the_interface_and_the_keys_override_them() {
    let classic = Config::parse("").unwrap().effects;
    assert_eq!(classic, EffectsConfig::default_for(Interface::Classic));
    assert!(!classic.window_animation && !classic.hover_fade && !classic.taskbar_slide);
    assert_eq!((classic.window_open_ms, classic.window_close_ms), (250, 200));
    assert_eq!(classic.window_scale, 0.95);
    assert_eq!((classic.hover_in_ms, classic.hover_out_ms), (120, 250));
    let blue = Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap().effects;
    assert_eq!(blue, classic, "Blue is still by default");
    let glass = Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap().effects;
    assert!(glass.window_animation && glass.hover_fade && glass.taskbar_slide);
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
fn a_desktop_switch_of_no_style_or_of_0_ms_is_no_animation() {
    let moves = |keys: &str| {
        Config::parse(&format!("[workspaces]\n{keys}\n")).unwrap().workspace_animation.enabled()
    };
    assert!(moves("animation = \"fade\""));
    assert!(!moves("animation = \"none\""));
    assert!(!moves("animation = \"fade\"\nanimation_ms = 0"));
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

#[test]
fn the_mouse_and_the_touchpad_keep_their_own_values() {
    let c = Config::parse(
        "[mouse]\nspeed = -0.5\nscroll_speed = 2.5\nnatural_scroll = true\n\
         [touchpad]\nspeed = 1\nscroll_speed = 0.5\nleft_handed = true\n",
    )
    .unwrap();
    let (mouse, pad) = (c.mouse, c.touchpad.pointer);
    assert_eq!((mouse.speed, mouse.scroll_speed), (-0.5, 2.5));
    assert_eq!((pad.speed, pad.scroll_speed), (1.0, 0.5));
    assert!(mouse.natural_scroll && !mouse.left_handed);
    assert!(!pad.natural_scroll && pad.left_handed);
}

#[test]
fn retired_keys_still_load_and_are_named() {
    let c = Config::parse(
        "renderer = \"vulkan\"\nsystem_icons = [\"my-network-places\"]\n\n[[outputs]]\nname = \"DP-1\"\ncolor_profile = \"dell.icc\"\nhdr = \"yes\"\n\n[[outputs]]\nname = \"eDP-1\"\nhdr = true\n",
    )
    .expect("retired keys parse whatever their value");
    assert_eq!(
        c.retired,
        [
            "renderer",
            "system_icons: my-network-places",
            "outputs.DP-1.color_profile",
            "outputs.DP-1.hdr",
            "outputs.eDP-1.hdr"
        ]
    );
    assert!(Config::parse("terminal = \"foot\"\n").unwrap().retired.is_empty());
    let c = Config::parse("desktop_extensions = \"hide\"\n[wallpaper]\nlock_screen = false\n");
    assert!(!c.unwrap().folders.hide_extensions);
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
fn window_snapping_is_on_by_default_and_the_grids_and_other_old_keys_are_ignored() {
    let c = Config::parse("").unwrap();
    assert!(c.window_snapping.enabled);
    assert!(c.window_snapping.picker);
    assert!(c.window_snapping.layouts.is_empty(), "built-in layouts");
    let old = Config::parse(
        "[display]\nall_gpus = true\n\
         [window_snapping]\nthreshold = 20\ncolumns = 2\ncolumn_weights = [1, 1]\n\
         rows = 2\nrow_weights = [1]\n\n[[outputs]]\nname = \"DP-2\"\n\
         [outputs.window_snapping]\ncolumn_weights = [1, 2, 1]\nbogus = 1\n",
    )
    .expect("the grid's keys parse and are ignored");
    assert!(old.window_snapping.enabled);
    assert!(Config::parse("[window_snapping]\nbogus = 1\n").is_err(), "a typo still fails");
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
fn a_parse_error_names_the_line_and_column_toml_names_and_quotes_no_line() {
    for text in [
        "terminal = \"foot secret\n",
        "[taskbar]\nx = 1\n[taskbar]\ny = 2\n",
        "terminal\n",
        "a = [",
        "a = \"é\" b\n",
        "a = 1\n\n  b c = 2\n",
    ] {
        let toml = toml::from_str::<toml::Table>(text).unwrap_err().to_string();
        let e = Config::parse_lenient(text).unwrap_err();
        let (line, column) = e.at.unwrap();
        let header = format!("TOML parse error at line {line}, column {column}\n");
        assert!(toml.starts_with(&header), "{text:?}: {toml}");
        let told = e.to_string();
        assert!(told.starts_with(&format!("line {line}, column {column}: ")), "{told}");
        assert!(!told.contains("secret"), "{told}");
    }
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
    let builds = std::cell::Cell::new(0);
    let build = |file| {
        builds.set(builds.get() + 1);
        Config::from_file(file)
    };
    let (c, dropped, base) = super::lenient_over(good, &toml::Table::new(), build).unwrap();
    assert!(dropped.is_empty());
    assert_eq!(builds.get(), 1, "a good file is read whole");
    assert_eq!(c.taskbar.position, reprisekit::taskbar::Edge::Top);
    let bad = "terminal = 5\n[taskbar]\nposition = \"botom\"\nauto_hide = true\n";
    let (c, dropped, _) = super::lenient_over(bad, &base, Config::from_file).unwrap();
    let keys: Vec<&str> = dropped.iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, ["taskbar.position", "terminal"]);
    assert_eq!(c.taskbar.position, reprisekit::taskbar::Edge::Top);
    assert_eq!(c.terminal, "foot");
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

    let bind = |keys: &str| format!("[[keybinds]]\nkeys = {keys}\naction = \"lock\"\n");
    let (a, b, bad) = (bind("\"Super+F9\""), bind("\"Super+F10\""), bind("9"));
    let good = format!("{a}{b}");
    let (_, _, base) = super::lenient_over(&good, &toml::Table::new(), Config::from_file).unwrap();
    for (text, len, back) in [(format!("{a}{bad}"), 2, true), (format!("{bad}{a}{b}"), 2, false)] {
        let (_, dropped, table) = super::lenient_over(&text, &base, Config::from_file).unwrap();
        assert_eq!(table["keybinds"].as_array().unwrap().len(), len, "{text}");
        assert_eq!(dropped[0].kept, back, "{text}");
    }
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
    assert_eq!(c.interface, Interface::Blue);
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
fn an_unknown_lock_media_reads_as_off() {
    for bad in ["\"none\"", "\"Title\"", "false", "1"] {
        let c = Config::parse(&format!("[lock]\nmedia = {bad}\n")).unwrap();
        assert_eq!(c.lock.media, LockMedia::Off, "media = {bad}");
    }
}

#[test]
fn a_value_is_kept_in_the_unit_and_the_range_that_reprise_uses() {
    let c = Config::parse(
        "startmenu_places = ['run', 'run']\ndesktop_widgets = ['clock', 'clock']\n\
         [lock]\naway_device = \" aa:bb:cc:dd:ee:0f \"\n[screenshot]\ndelay = 600\n\
         [accessibility]\nslow_keys_delay = 0.3\nbounce_keys_delay = 0.1\n\
         mouse_keys_acceleration = 0.5\n",
    )
    .unwrap();
    assert_eq!((c.startmenu_places.len(), c.desktop_widgets.len()), (1, 1), "each once");
    assert_eq!(c.lock.away_device, "AA:BB:CC:DD:EE:0F");
    assert_eq!(c.screenshot.delay, SHOT_DELAY_MAX);
    let a = c.accessibility;
    assert_eq!(
        (a.slow_keys_delay, a.bounce_keys_delay, a.mouse_keys_acceleration),
        (300, 100, 500)
    );
}

#[test]
fn reduce_motion_turns_every_motion_off_whatever_its_own_key_says() {
    let text = "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n\
                window_animation = true\nhover_fade = true\ntaskbar_slide = true\n\
                taskbar_hide_ms = 300\ntask_button_slide = true\nmenu_animation = \"slide\"\n\
                session_fade = true\nlogon_animation = true\npeek_fade = true\n\
                tooltip_fade = true\npreview_fade = true\nswitcher_fade = true\n\
                switcher_glide = true\nminimize_animation = true\n\
                [workspaces]\nanimation = \"slide\"\nanimation_ms = 300\n";
    let c = Config::parse(text).unwrap();
    let still = EffectsConfig {
        window_animation: false,
        hover_fade: false,
        taskbar_slide: false,
        taskbar_hide_ms: 0,
        task_button_slide: false,
        menu_animation: MenuAnimation::None,
        session_fade: false,
        logon_animation: false,
        peek_fade: false,
        tooltip_fade: false,
        preview_fade: false,
        switcher_fade: false,
        switcher_glide: false,
        minimize_animation: false,
        reduce_motion: true,
        // Times of the motions above.
        window_open_ms: 250,
        window_close_ms: 200,
        window_scale: 0.95,
        hover_in_ms: 120,
        hover_out_ms: 250,
        session_fade_in_ms: 600,
        session_fade_out_ms: 400,
    };
    assert_eq!(c.effects, still);
    assert!(!c.workspace_animation.enabled());
    assert_eq!(c.workspace_animation.ms, 0, "a lifted swipe lands at once");
    assert_eq!(c.effects.motion_ms(350), 0);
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
