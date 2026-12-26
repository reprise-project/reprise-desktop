use super::fields::{FIELDS, Field, GLASS_STYLE, INTERFACE};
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
        let shown = Settings::for_look(interface.name(), style.name());
        let mut doc = toml_edit::DocumentMut::new();
        for f in FIELDS {
            let v = f.value(&shown);
            // Empty text is the key left out.
            if v.as_str() != Some("") {
                repriseconf::set(&mut doc, f.key(), v).unwrap();
            }
        }
        repriseconf::set(&mut doc, &INTERFACE, interface.name().into()).unwrap();
        repriseconf::set(&mut doc, &GLASS_STYLE, style.name().into()).unwrap();
        assert_eq!(
            Config::parse(&doc.to_string()),
            Ok(Config::default_for_style(interface, style)),
            "{interface:?} {style:?}: every key written as the sheet shows it parses to the defaults"
        );
    }
}

#[test]
fn every_choice_list_holds_the_configs_values() {
    use crate::tabletpage;
    use repriseconf::config::{
        AppearanceMode, ClickMethod, FontSmoothing, HotCorner, LockMedia, MenuAnimation,
        ShotFormat, SwitchStyle, SwitcherStyle, TaskbarButtons, TitleDoubleClick, VisualBell,
    };
    use repriseconf::{keybind, recording, remote};
    use reprisefs::{program, stillfile};
    use reprisekit::{glass, raster, startpanel, style, switcher, taskbar, text, wallpaper, water};
    macro_rules! names {
        ($($list:expr => $of:ty,)+) => {
            vec![$(($list, <$of>::ALL.map(<$of>::name).to_vec())),+]
        };
    }
    let lists: Vec<(&Choices, Vec<&str>)> = names! {
        TASKBAR_BUTTONS => TaskbarButtons,
        TITLE_DOUBLE_CLICKS => TitleDoubleClick,
        STARTMENU_STYLES => Interface,
        STARTMENU_POWERS => startpanel::PowerButton,
        TASKBAR_POSITIONS => taskbar::Edge,
        CLICK_METHODS => ClickMethod,
        VISUAL_BELLS => VisualBell,
        SWITCHER_STYLES => SwitcherStyle,
        SWITCHER_SIZES => switcher::Size,
        HOT_CORNERS => HotCorner,
        SWITCH_ANIMATIONS => SwitchStyle,
        LOCK_MEDIA => LockMedia,
        MENU_ANIMATIONS => MenuAnimation,
        PAGER_MARKS => taskbar::PagerMark,
        FONT_SMOOTHINGS => FontSmoothing,
        SUBPIXELS => raster::Subpixel,
        CONTRASTS => text::Contrast,
        MODES => AppearanceMode,
        GLASS_MATERIALS => glass::Material,
        GLASS_NOTIFY_STYLES => style::SheetShape,
        GLASS_FRAMES => glass::Frame,
        GLASS_STYLES => glass::Style,
        INTERFACES => Interface,
        REMOTE_QUALITIES => remote::Quality,
        REMOTE_ENCODERS => remote::EncoderChoice,
        SHOT_FORMATS => ShotFormat,
        PNG_COMPRESSIONS => stillfile::PngLevel,
        VIDEO_CODECS => recording::Codec,
        RATE_MODES => recording::RateMode,
        AUDIO_CODECS => recording::AudioCodec,
        POSITIONS => wallpaper::Position,
        SCRIPT_OPENS => program::ScriptOpen,
        SCRIPT_ENDS => program::ScriptEnd,
    };
    let sorted = |mut v: Vec<&'static str>| {
        v.sort_unstable();
        v
    };
    for (list, names) in lists {
        assert_eq!(sorted(list.iter().map(|r| r.0).collect()), sorted(names));
    }
    let styles = ["off"].into_iter().chain(WATER_STYLES.iter().map(|r| r.0));
    assert!(styles.eq(water::Water::ALL.map(water::Water::name)));
    assert!(TEXT_SIZES.iter().map(|r| r.0).eq(repriseconf::config::TEXT_SIZES.map(i64::from)));
    assert_eq!(ENCODERS.last().map(|r| r.0), Some("software"), "the CPU encoder's own row");
    for (v, _) in tabletpage::CHOICES.iter().filter(|r| !["", "mode"].contains(&r.0)) {
        assert!(keybind::describe(v).is_some() || keybind::check(v) == Ok(()), "{v}");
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
    assert_eq!((s.kb_layout.as_str(), s.kb_variant.as_str()), ("us,hu", ",qwerty"));
    assert!(!s.move_layout_up(0));
    assert!(s.move_layout_up(1));
    assert_eq!((s.kb_layout.as_str(), s.kb_variant.as_str()), ("hu,us", "qwerty,"));
    assert!(!s.move_layout_down(1), "the last stays last");
    assert!(s.move_layout_down(0));
    assert_eq!((s.kb_layout.as_str(), s.kb_variant.as_str()), ("us,hu", ",qwerty"));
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
    assert_eq!(s.layouts(), [("us".into(), String::new()), ("hu".into(), String::new())]);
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
    assert_eq!(COMPOSE_KEY.set(opts, "compose:ralt"), "caps:shift,compose:ralt");
    assert_eq!(CAPS_LOCK.get(opts), "", "caps:shift is no Caps Lock row");
    assert_eq!(CAPS_LOCK.set(opts, "caps:escape"), "compose:lwin-altgr,caps:shift,caps:escape");
}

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
fn a_removed_key_leaves_its_comments_in_the_file() {
    let last = "[fonts]\nsize_px = 12\n# the size above is the only key here\nantialias = true\n";
    let icons = "desktop_icons = false         # the desktop shows no icons\n";
    type Change = fn(&mut Settings);
    let rows: [(&str, Change, &str); 3] = [
        (COMMENTED, |s| s.desktop_icons = true, icons),
        (COMMENTED, |s| s.taskbar_height = 28, "taskbar_height = 32\n"),
        (last, |s| s.font_antialias = false, "antialias = true\n"),
    ];
    for (text, change, line) in rows {
        let mut s = load(text);
        change(&mut s);
        assert!(text.contains(line));
        assert_eq!(saved(text, &s), text.replace(line, ""));
    }
}

#[test]
fn rebase_takes_the_files_values_and_keeps_the_ones_the_sheet_moved() {
    let base = load("");
    let mut want = base.clone();
    want.sticky_keys = true;
    let edited = "[accessibility]\nmouse_keys = true\nsticky_keys = false\n";
    let fresh = load(edited);
    assert!(rebase(&mut want, &base, &fresh).is_empty());
    assert!(want.mouse_keys, "an untouched value follows the file");
    assert!(want.sticky_keys, "a moved value stays pending");
    let out = save(edited, &want, &fresh).expect("parses");
    assert_eq!(
        out, "[accessibility]\nmouse_keys = true\nsticky_keys = true\n",
        "Apply writes only the moved value"
    );
}

/// What `file` holds once `mine`, made on `text`, is applied to it. None where the two do not go
/// together.
fn met(text: &str, mine: impl Fn(&mut Settings), file: &str) -> Option<Settings> {
    let (base, fresh) = (load(text), load(file));
    let mut want = base.clone();
    mine(&mut want);
    let unseen = save(file, &want, &base).ok().map(|text| load(&text));
    let fits = rebase(&mut want, &base, &fresh).is_empty();
    let seen = load(&save(file, &want, &fresh).expect("saves"));
    if !fits {
        assert_eq!((unseen, want), (None, fresh), "nothing is written and the file's shows");
        return None;
    }
    assert_eq!(unseen.as_ref(), Some(&seen), "whether the sheet saw the file change or not");
    Some(seen)
}

#[test]
fn an_edit_of_a_list_leaves_the_other_rows_as_the_file_has_them_by_then() {
    use crate::startmenu::{Entry, put, rename, take};
    let menu = "[[startmenu]]\nlabel = \"A\"\ncommand = \"xterm\"\n\
        [[startmenu]]\nlabel = \"F\"\n\
        [[startmenu.items]]\nlabel = \"See\"\ncommand = \"xterm\"\n";
    let named = |at: &'static [usize], to: &'static str| {
        move |s: &mut Settings| assert!(rename(&mut s.startmenu, at, to))
    };
    let out = |s: &mut Settings| {
        let row = take(&mut s.startmenu, &[1, 0]).expect("the row");
        put(&mut s.startmenu, &[0], row).expect("a place");
    };
    let see = menu.replace("See", "See2");
    let renamed = load(&menu.replace("\"A\"", "\"A2\"").replace("See", "See2"));
    let both = met(menu, named(&[0], "A2"), &see).expect("two rows");
    assert_eq!(both.startmenu, renamed.startmenu);
    assert_eq!(met(menu, out, &see), None, "moved here, renamed there");
    let mine = |s: &mut Settings| s.startmenu.push(Entry::program("Mine", "", "mine".into()));
    let own = "[[startmenu_changes]]\nlabel = \"Own\"\ncommand = \"own\"\n";
    let both = met("", mine, own).expect("two new rows").startmenu;
    assert_eq!(both.len(), 2 + load("").startmenu.len(), "{both:?}");

    let rules =
        |ids: [&str; 3]| ids.map(|id| format!("[[window_rules]]\napp_id = \"{id}\"\n")).concat();
    let down = |s: &mut Settings| s.window_rules.swap(0, 1);
    let abc = rules(["a", "b", "c"]);
    assert_eq!(met(&abc, down, &rules(["c", "a", "b"])), None, "two orders");
    let wide = |s: &mut Settings| s.window_rules[2].size = Some([800, 600]);
    assert_eq!(met(&abc, wide, &format!("{abc}title = \"x\"\n")), None, "one rule, two keys");

    let bind = "[[keybinds]]\nkeys = \"Super+F10\"\naction = \"lock\"\n";
    let lock = |s: &mut Settings| s.shortcuts.push(Shortcut::new("Super+F9", "lock", ""));
    let both = met("", lock, bind).expect("two binds").shortcuts;
    let locks = both.iter().filter(|b| b.action == "lock");
    let keys: Vec<&str> = locks.map(|b| b.keys.as_str()).collect();
    assert_eq!(keys, ["Super+l", "Super+F10", "Super+F9"]);
    let on_f10 = |s: &mut Settings| s.shortcuts.push(Shortcut::new("Super+F10", "run", ""));
    assert_eq!(met("", on_f10, bind), None, "two new binds on one chord");
    let elsewhere = |s: &mut Settings| {
        let i = s.shortcuts.iter().position(|b| b.keys == "Super+F10").expect("the bind");
        replace(s, i, Shortcut::new("Super+F9", "lock", ""));
    };
    assert_eq!(met(bind, elsewhere, &bind.replace("lock", "run")), None, "one bind");
    // The file's bind now stands for Super+l, which is no change to it.
    let off = format!("{bind}[[keybinds]]\nkeys = \"Super+l\"\naction = \"none\"\n");
    let both = met(bind, elsewhere, &off).expect("a bind and a default").shortcuts;
    let locks: Vec<&str> =
        both.iter().filter(|b| b.action == "lock").map(|b| b.keys.as_str()).collect();
    assert_eq!(locks, ["Super+F9"]);

    let asked =
        PROGRAMS.replace("[portal]", "[[global_shortcuts]]\napp = \"new\"\nid = \"x\"\n[portal]");
    let forgot = |s: &mut Settings| {
        s.programs.remove(1);
        s.denied.clear();
    };
    let s = met(PROGRAMS, forgot, &asked.replace("\"n\"", "\"n\", \"o\"")).expect("programs");
    let ids: Vec<&str> = s.programs.iter().map(|p| p.id.as_str()).collect();
    assert_eq!((ids, s.denied), (vec!["talk", "x"], vec!["o".to_string()]));
    let f9 = |s: &mut Settings| s.programs[0].keys = "Super+F9".into();
    let s = met(PROGRAMS, f9, &PROGRAMS.replace("Hold to", "Press to")).expect("keys and a text");
    assert_eq!(s.programs[0], p("t", "talk", "Press to talk", "Super+F9"));
    assert_eq!(met(PROGRAMS, f9, &PROGRAMS.replace("Pause", "Super+F8")), None, "two new keys");
    let on_f9 = "[[keybinds]]\nkeys = \"Super+F9\"\naction = \"run\"\n";
    assert_eq!(
        met(PROGRAMS, f9, &format!("{on_f9}{PROGRAMS}")),
        None,
        "a program's keys here, a bind there"
    );
    let given = PROGRAMS.replace("Pause", "Super+F9");
    assert_eq!(met(PROGRAMS, lock, &given), None, "a bind here, a program's keys there");
    let second = |s: &mut Settings| s.programs[1].keys = "Super+F9".into();
    assert_eq!(met(PROGRAMS, second, &given), None, "two programs");
    let off = format!("[[keybinds]]\nkeys = \"Super+q\"\naction = \"none\"\n{PROGRAMS}");
    let back = |s: &mut Settings| {
        let i = s.shortcuts.iter().position(|b| b.keys == "Super+q").expect("the default");
        replace(s, i, Shortcut::new("Super+q", "lock", ""));
    };
    assert_eq!(met(&off, back, &off.replace("Pause", "Super+q")), None, "a freed default");

    let picture = |s: &mut Settings| {
        let (name, wallpaper) = ("DP-1".to_string(), "/a.png".to_string());
        s.output_wallpapers.push(OutputWallpaper { name, wallpaper, ..Default::default() })
    };
    let other = "[[outputs]]\nname = \"DP-2\"\nwallpaper = \"/b.png\"\n";
    let both = met("", picture, other).expect("two monitors").output_wallpapers;
    assert_eq!(both.len(), 2, "{both:?}");
    assert_eq!(met("", picture, &other.replace("DP-2", "DP-1")), None, "one monitor");
    let own = |s: &mut Settings| s.output_wallpapers[0].wallpaper = "/a.png".into();
    let named = format!("{other}monitor = \"Dell||\"\n");
    let s = met(other, own, &named).expect("the Display page named the monitor meanwhile");
    let (monitor, wallpaper) = (Some("Dell||".into()), "/a.png".into());
    let want = OutputWallpaper { name: "DP-2".into(), monitor, wallpaper, position: String::new() };
    assert_eq!(s.output_wallpapers, [want]);
}

#[test]
fn a_list_of_values_keeps_what_each_side_did_to_it() {
    type Of = fn(&mut Settings) -> &mut Vec<String>;
    type List = &'static [&'static str];
    let (names, pictures): (Of, Of) = (|s| &mut s.desktop_names, |s| &mut s.wallpaper_desktops);
    let (trusted, widgets): (Of, Of) = (|s| &mut s.clipboard_trusted, |s| &mut s.desktop_widgets);
    let held = |of: Of, list: &[&str]| {
        let mut s = Settings::default();
        *of(&mut s) = list.iter().map(|v| v.to_string()).collect();
        save("", &s, &Settings::default()).expect("saves")
    };
    let rows: [(Of, List, List, List, Option<List>); 7] = [
        (names, &["Work", "Chat"], &["Mail", "Chat"], &["Work", "Music"], Some(&["Mail", "Music"])),
        (names, &["Work"], &["Mail"], &["Home"], None),
        (pictures, &[], &["", "/a.png"], &["/b.png"], Some(&["/b.png", "/a.png"])),
        (trusted, &["a", "b"], &["a", "b", "c"], &["b"], Some(&["b", "c"])),
        (trusted, &["a", "b"], &["b"], &["a", "b", "d"], Some(&["b", "d"])),
        (widgets, &["clock"], &["clock", "meter"], &["calendar"], Some(&["calendar", "meter"])),
        (trusted, &["a", "b", "c"], &["b", "c", "a"], &["a", "c", "b"], Some(&["a", "c", "b"])),
    ];
    for (of, base, mine, file, want) in rows {
        let list = |s: &mut Settings| *of(s) = mine.iter().map(|v| v.to_string()).collect();
        let met = met(&held(of, base), list, &held(of, file)).map(|mut s| of(&mut s).clone());
        let want = want.map(|list| list.iter().map(|v| v.to_string()).collect::<Vec<_>>());
        assert_eq!(met, want, "{base:?}, {mine:?} here and {file:?} in the file");
    }
}

#[test]
fn rebase_takes_the_colours_the_sheet_only_shows() {
    let base = load("[appearance]\ninterface = \"glass\"\n");
    let mut want = base.clone();
    let fresh = load("[appearance]\ninterface = \"glass\"\n[colors]\nactive_title = \"#102030\"\n");
    assert_ne!(base, fresh);
    assert!(rebase(&mut want, &base, &fresh).is_empty());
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
fn save_refuses_a_file_that_does_not_parse() {
    let broken = "terminal = \"foot\"\n[metrics\nframe_width = 4\n";
    let mut s = load(broken);
    s.terminal = "kitty".into();

    let err =
        save(broken, &s, &Settings::default()).expect_err("a broken file is not ours to rewrite");
    assert!(!err.is_empty());
}

#[test]
fn glass_under_a_high_contrast_scheme_shows_no_wallpaper_unless_one_is_set() {
    let glass = "[appearance]\ninterface = \"glass\"\n";
    assert!(!load(glass).wallpaper.is_empty(), "Glass's own built-in");
    let scheme = format!("{glass}color_scheme = \"High Contrast Black\"\n");
    assert_eq!(load(&scheme).wallpaper, "", "the scheme's colour");
    let set = format!("{scheme}[wallpaper]\nimage = \"/w/a.jpg\"\n");
    assert_eq!(load(&set).wallpaper, "/w/a.jpg", "a picture that is set stays");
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
fn load_ignores_a_file_that_does_not_parse() {
    assert_eq!(load("terminal = "), Settings::default());
}

#[test]
fn save_rewrites_only_the_key_that_changed() {
    let mut s = load(SAMPLE);
    s.terminal = "kitty".into();
    let out = saved(SAMPLE, &s);
    assert_eq!(out, SAMPLE.replace("\"foot\"", "\"kitty\""));
    assert!(out.contains("# what Super+Return runs"), "the trailing comment survives: {out}");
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
fn save_writes_the_font_family_back_as_an_array() {
    let mut s = load(SAMPLE);
    s.font_family = "Verdana, Tahoma".into();
    let out = saved(SAMPLE, &s);
    assert!(out.contains("family = [\"Verdana\", \"Tahoma\"]"), "{out}");
    assert_eq!(load(&out).font_family, "Verdana, Tahoma");
}

#[test]
fn save_starts_a_file_from_nothing() {
    let s = Settings { taskbar_height: 32, ..Settings::default() };
    let out = saved("", &s);
    assert_eq!(out, "[metrics]\ntaskbar_height = 32\n");
    assert_eq!(load(&out).taskbar_height, 32);
}

#[test]
fn a_glass_colour_no_swatch_names_is_the_custom_one() {
    assert_eq!(load("[glass]\ncolor = \"#102030\"\n").glass_custom, "#102030");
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
fn older_icon_names_load_as_the_current_ones() {
    let s = load("system_icons = [\"my-computer\", \"my-network-places\", \"recycle-bin\"]\n");
    assert_eq!(s.system_icons, ["computer", "recycle-bin"]);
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
    assert_eq!(out, "[appearance]\ninterface = \"glass\"\n", "no Glass default is pinned");
    assert_eq!(load(&out), want);
    let base = want.clone();
    want.interface = "classic".into();
    switch_interface(&mut want, "glass", &out, &base);
    let out = save(&out, &want, &base).expect("parses");
    assert_eq!(out, "", "Classic is the default, so the key and its table go");
}

#[test]
fn a_shake_of_auto_reads_as_the_interfaces_default() {
    let glass = "[appearance]\ninterface = \"glass\"\n";
    assert!(load(&format!("{glass}[windows]\nshake = \"auto\"\n")).window_shake);
}

#[test]
fn a_dark_schedule_loads_as_its_mode_and_picking_light_or_dark_ends_it() {
    let night = load("[appearance]\ninterface = \"glass\"\nmode = \"night\"\n");
    assert_eq!(night.mode, "night");
    let text = "[appearance]\nmode = \"hours\"\ndark_from = \"22:00\"\n";
    let base = load(text);
    assert_eq!(
        (base.mode.as_str(), base.dark_from.as_str(), base.dark_to.as_str()),
        ("hours", "22:00", "07:00")
    );
    let dark = Settings { mode: "dark".into(), ..base.clone() };
    let saved = save(text, &dark, &base).unwrap();
    let c = repriseconf::config::Config::parse(&saved).unwrap();
    assert!(c.dark && !c.mode.mode.scheduled(), "no schedule left: {saved}");
}

#[test]
fn save_round_trips_every_field() {
    let mut s = Settings::for_look("glass", "onyx");
    for f in FIELDS {
        match f {
            Field::Text(k, _) if [INTERFACE, GLASS_STYLE].contains(k) => {}
            Field::Text(_, at) => at.get_mut(&mut s).push('x'),
            Field::List(_, at) => *at.get_mut(&mut s) = "one, two".into(),
            Field::Words(_, at) => *at.get_mut(&mut s) = "1:1 2:1".into(),
            Field::Int(_, at) => *at.get_mut(&mut s) += 1,
            Field::Tenths(_, at, (low, high)) => {
                let v = at.get_mut(&mut s);
                *v = if *v < *high { *v + 1 } else { *low };
            }
            Field::Flag(_, at) => *at.get_mut(&mut s) ^= true,
            Field::Names(_, at) => at.get_mut(&mut s).retain(|n| n != "home"),
            Field::Strings(_, at) | Field::Set(_, at) => at.get_mut(&mut s).push("more".into()),
        }
    }
    s.glass_custom = s.glass_color.clone();
    s.output_wallpapers = vec![
        crate::model::OutputWallpaper {
            name: "DP-1".into(),
            monitor: None,
            wallpaper: "reprise:fold/sand".into(),
            position: String::new(),
        },
        crate::model::OutputWallpaper {
            name: "Virtual-2".into(),
            monitor: None,
            wallpaper: "~/w/b.png".into(),
            position: "center".into(),
        },
    ];
    s.shortcuts = (default_shortcuts().into_iter())
        .map(|b| match b.keys.as_str() {
            "Super+t" => Shortcut::new("Super+t", "spawn", "foot"),
            _ => b,
        })
        .collect();
    s.startmenu = vec![crate::startmenu::Entry::item(
        "&Web",
        "web-browser",
        crate::startmenu::Target::Command("firefox".into()),
    )];
    s.tablet_pads = vec![crate::tabletpage::PadEntry {
        name: "Wacom*".into(),
        buttons: [(1, "zoom-in".to_string())].into(),
        turns: [("ring_up", "ctrl+plus".into())].into(),
        ..Default::default()
    }];
    s.window_rules = vec![crate::windowrules::Rule {
        app_id: "foot".into(),
        desktop: Some(2),
        ..Default::default()
    }];
    let out = saved(SAMPLE, &s);
    assert_eq!(load(&out), s);
    let mut keys = keys();
    keys.sort_by_key(|k| (k.table, k.name));
    let twice: Vec<_> = keys.windows(2).filter(|w| w[0] == w[1]).map(|w| w[0]).collect();
    assert_eq!(twice, [], "each key has one row");
}

#[test]
fn snap_layouts_write_as_an_array_and_read_back() {
    let want = Settings {
        snap_picker: false,
        snap_layouts: "1|1,2|1  1:2|1:2".into(),
        ..Settings::default()
    };
    let out = saved("", &want);
    assert!(out.contains(r#"layouts = ["1|1", "2|1", "1:2|1:2"]"#), "{out}");
    assert!(out.contains("picker = false"), "{out}");
    let got = load(&out);
    assert!(!got.snap_picker);
    assert_eq!(got.snap_layouts, "1|1 2|1 1:2|1:2");
    let cleared = Settings { snap_layouts: String::new(), ..got.clone() };
    let out = save(&out, &cleared, &got).unwrap();
    assert!(!out.contains("layouts"), "empty is the default: {out}");
}

#[test]
fn validate_refuses_a_snap_layout_the_compositor_would() {
    let base = Settings::default();
    let with = |l: &str| Settings { snap_layouts: l.into(), ..Settings::default() };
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
        Err(r#"Layout 3 (1:9): "9" is not a number of parts. A band splits into 1 to 6 parts."#
            .into())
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
fn every_compositor_action_bound_in_the_file_lets_apply_through() {
    for (id, ..) in repriseconf::keybind::ACTION_NAMES {
        let s = load(&format!("[[keybinds]]\nkeys = \"Super+F9\"\naction = \"{id}\"\n"));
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
fn the_gpu_the_file_names_is_read_and_left_alone() {
    let text = "[display]\ngpu = \"/dev/dri/card1\"\n";
    let s = load(text);
    assert_eq!(s.display_gpu.as_deref(), Some(std::path::Path::new("/dev/dri/card1")));
    let out = save(text, &Settings { shm_gpu_copy: true, ..s.clone() }, &s).unwrap();
    assert_eq!(out, format!("{text}shm_gpu_copy = true\n"));
}

#[test]
fn a_changed_shortcut_leaves_the_files_comments_and_every_other_row_in_its_place() {
    let row = |keys: &str, action: &str| format!("keys = \"{keys}\"\naction = \"{action}\"\n");
    let mine = format!(
        "# my terminal\n[[keybinds]]\nkeys = \"Super+t\"\naction = \"spawn\"\ncommand = \"foot\"\n\n\
         # never by mistake\n[[keybinds]]\nkeys = \"super+q\" # Alt+F4 does\naction = \"none\"\n\n\
         # as it comes\n[[keybinds]]\n{}\n\
         # lock it\n[[keybinds]]\nkeys = \"Super+F9\" # by hand\naction = \"lock\"\n\n\
         # not yet\n[[keybinds]]\nkeys = \"Super+F10\"\nacton = \"lock\"\n\n\
         # off for now\n[[keybinds]]\n{}\n\
         [[keybinds]]\n{}",
        row("Super+e", "explorer"),
        row("Super+F8", "none"),
        row("Super+F11", "lock"),
    );
    let two = format!(
        "# my keys\n\n[[keybinds]]\n{}\n[[keybinds]]\n{}\n[[keybinds]]\n{}",
        row("Super+Return", "terminal"),
        row("Super+Down", "snap-down"),
        row("Super+F11", "lock"),
    );
    for (text, was, now, noted) in [
        (mine.as_str(), ("Super+F11", "lock"), ("Super+F12", "lock"), true),
        (&mine, ("Super+e", "explorer"), ("Super+e", "lock"), true),
        (&two, ("Super+Return", "terminal"), ("Super+Return", "lock"), true),
        (&two, ("Super+Down", "snap-down"), ("Super+Down", "lock"), false),
    ] {
        let base = load(text);
        let mut want = base.clone();
        let i = want.shortcuts.iter().position(|b| b.keys == was.0).unwrap();
        replace(&mut want, i, Shortcut::new(now.0, now.1, ""));
        let changed = text.replacen(&row(was.0, was.1), &row(now.0, now.1), 1);
        assert_ne!(changed, text, "{was:?}");
        assert_eq!(save(text, &want, &base).unwrap(), changed, "{was:?}");
        let back = save(&changed, &base, &load(&changed)).unwrap();
        assert_eq!(
            back,
            if noted {
                text.to_string()
            } else {
                text.replacen(&format!("[[keybinds]]\n{}\n", row(was.0, was.1)), "", 1)
            },
            "{was:?} back"
        );
    }
}

#[test]
fn a_list_written_on_one_line_is_changed_and_what_is_no_list_is_refused() {
    let program = "global_shortcuts = [{ app = \"t\", id = \"talk\", keys = \"F8\" }]\n";
    let bind = "keybinds = [{ keys = \"Super+F9\", action = \"lock\" }]\n";
    let pad = "tablet_pads = [{ name = \"Pad\", ring_step = 10 }]\n";
    let rule = "window_rules = [{ app_id = \"foot\" }]\n";
    let moved = |s: &mut Settings| {
        s.programs.iter_mut().for_each(|p| p.keys = "F9".into());
        s.shortcuts.push(Shortcut::new("Super+F10", "lock", ""));
        crate::tabletpage::bind(
            &mut s.tablet_pads,
            "Pad",
            crate::tabletpage::Slot::Button(1),
            "ctrl+z",
        );
        s.window_rules
            .push(crate::windowrules::Rule { app_id: "kate".into(), ..Default::default() });
    };
    let text = format!("{program}{bind}{pad}{rule}");
    let base = load(&text);
    let mut want = base.clone();
    moved(&mut want);
    let out = save(&text, &want, &base).unwrap();
    assert_eq!(load(&out), want, "{out}");
    for name in ["keybinds", "tablet_pads", "window_rules"] {
        for text in [format!("{name} = [\"x\"]\n"), format!("[{name}]\nkeys = \"x\"\n")] {
            let base = load(&text);
            let mut want = base.clone();
            moved(&mut want);
            assert!(save(&text, &want, &base).unwrap_err().starts_with(name), "{text}");
        }
        let head = format!("{name} = [\n  # old\n  ");
        let text = format!("{name} = [\n  # old\n] # mine\n");
        let base = load(&text);
        let mut want = base.clone();
        moved(&mut want);
        let out = save(&text, &want, &base).unwrap();
        assert!(out.starts_with(&head) && out.contains(" },\n] # mine\n"), "{out}");
    }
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
    assert!(!s.shortcuts.iter().any(|b| b.action == "none"), "{:?}", s.shortcuts);
    assert!(s.shortcuts.contains(&Shortcut::new("Super+w", "lock", "")));
}

#[test]
fn remove_on_a_default_sets_it_to_none_and_an_action_brings_it_back() {
    let mut s = load(SAMPLE);
    let q = s.shortcuts.iter().position(|b| b.keys == "Super+q").unwrap();
    s.shortcuts.push(Shortcut::new("Super+F9", "lock", ""));
    let mut removed = s.clone();
    forget(&mut removed, q);
    let last = removed.shortcuts.len() - 1;
    forget(&mut removed, last);
    assert_eq!(removed.shortcuts[q], Shortcut::new("Super+q", "none", ""));
    assert_eq!(removed.shortcuts.len(), s.shortcuts.len() - 1);
    assert_eq!(validate(&removed, &s), Ok(()));
    let out = save(SAMPLE, &removed, &load(SAMPLE)).unwrap();
    assert_eq!(out[SAMPLE.len()..].trim(), "[[keybinds]]\nkeys = \"Super+q\"\naction = \"none\"",);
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
    assert!(out.starts_with(SAMPLE), "the rest of the file is untouched: {out}");
    assert_eq!(
        out[SAMPLE.len()..].trim(),
        "[[keybinds]]\nkeys = \"Super+F9\"\naction = \"spawn\"\ncommand = \"foot\"",
        "no default is copied into the file"
    );
    assert_eq!(load(&out), s);

    let mut removed = s.clone();
    let q = removed.shortcuts.iter().position(|b| b.keys == "Super+q").unwrap();
    removed.shortcuts[q] = Shortcut::new("Super+q", "none", "");
    removed.shortcuts[2] = Shortcut::new("Alt+Tab", "flip", "");
    let out = save(&out, &removed, &s).unwrap();
    assert!(
        out.contains("[[keybinds]]\nkeys = \"Super+q\"\naction = \"none\"\n"),
        "a default set to none is written as none: {out}"
    );
    assert!(out.contains("[[keybinds]]\nkeys = \"Alt+Tab\"\naction = \"flip\"\n"));
    let mut reread = removed.clone();
    reread.shortcuts.insert(2, Shortcut::new("Alt+F4", "none", ""));
    assert_eq!(load(&out), reread, "a default moved off its chord reads back as none");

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
    assert!(out.contains("[[keybinds]]\nkeys = \"Super+l\"\naction = \"none\"\n"), "{out}");
    let l = (base.shortcuts.iter()).position(|b| b.keys == "Super+l").unwrap();
    let back = load(&out);
    assert_eq!(back.shortcuts.len(), base.shortcuts.len(), "{back:?}");
    assert_eq!(back.shortcuts[l].keys, "Super+F9", "the lock bind reads as Super+l's moved");
}

#[test]
fn a_default_given_new_keys_reads_back_in_its_own_row() {
    let text = "[[keybinds]]\nkeys = \"Super+e\"\naction = \"none\"\n\n\
                [[keybinds]]\nkeys = \"Super+F9\"\naction = \"lock\"\n\n\
                [[keybinds]]\nkeys = \"Super+f\"\naction = \"explorer\"\n";
    let s = load(text);
    let mut want = default_shortcuts();
    let e = want.iter().position(|b| b.keys == "Super+e").unwrap();
    want[e] = Shortcut { stands_for: Some("Super+e"), ..Shortcut::new("Super+f", "explorer", "") };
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
fn both_defaults_of_an_action_moved_read_the_same_after_a_save() {
    let base = load("");
    let at = |keys: &str| (base.shortcuts.iter()).position(|b| b.keys == keys).unwrap();
    let (q, f4) = (at("Super+q"), at("Alt+F4"));
    let mut moved = base.clone();
    replace(&mut moved, q, Shortcut::new("Super+F12", "close", ""));
    assert_eq!(load(&saved("", &moved)).shortcuts, moved.shortcuts, "one of the two");
    replace(&mut moved, f4, Shortcut::new("Super+F11", "close", ""));
    assert_eq!(moved.shortcuts[q].stands_for, Some("Super+q"));
    assert_eq!(moved.shortcuts[f4].stands_for, Some("Alt+F4"));
    assert_eq!(load(&saved("", &moved)).shortcuts, moved.shortcuts);
}

#[test]
fn a_default_moved_beside_another_bind_of_its_action_stands_for_nothing() {
    let mut s = load("");
    let l = (s.shortcuts.iter()).position(|b| b.keys == "Super+l").unwrap();
    s.shortcuts.push(Shortcut::new("Super+F10", "lock", ""));
    replace(&mut s, l, Shortcut::new("Super+F9", "lock", ""));
    assert_eq!(s.shortcuts[l].stands_for, None);
    let back = load(&saved("", &s));
    assert!(back.shortcuts.iter().all(|b| b.stands_for.is_none()), "{back:?}");
    assert_eq!(back.shortcuts[l], Shortcut::new("Super+l", "none", ""));
}

#[test]
fn a_default_moved_onto_another_defaults_chord_reads_the_same_after_a_save() {
    let base = load("");
    let e = (base.shortcuts.iter()).position(|b| b.keys == "Super+e").unwrap();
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
    s.shortcuts.push(Shortcut::new("Ctrl+Nope", "close", ""));
    assert_eq!(
        validate(&s, &Settings::default()),
        Err("Ctrl+Nope: The key is not one the keyboard layout names, as in b, F5 or Return."
            .into())
    );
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
fn the_files_look_picks_the_defaults() {
    for (interface, style) in
        [("classic", "glass"), ("blue", "glass"), ("glass", "glass"), ("glass", "onyx")]
    {
        let look = format!(
            "[appearance]\ninterface = \"{interface}\"\n[glass]\nstyle = \"{style}\"\n\
             [taskbar]\npeek = false\n"
        );
        let want = Settings {
            interface: interface.into(),
            glass_style: style.into(),
            taskbar_peek: false,
            ..Settings::for_look(interface, style)
        };
        assert_eq!(load(&look), want);
    }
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

    let mut classic = load("");
    classic.taskbar_buttons = "combine".into();
    classic.taskbar_peek = true;
    let out = saved("", &classic);
    assert!(out.contains("buttons = \"combine\""), "{out}");
    assert!(out.contains("peek = true"), "{out}");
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
    for line in ["buttons = \"combine\"", "show_desktop_button = true", "style = \"onyx\""] {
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

#[test]
fn taskbar_keys_are_written_against_the_interface_on_disk_at_apply() {
    let glass = "[appearance]\ninterface = \"glass\"\n[taskbar]\nbuttons = \"never\"\n";
    let base = load(glass);
    let mut want = base.clone();
    want.taskbar_buttons = "combine".into();
    let classic = "[appearance]\ninterface = \"classic\"\n[taskbar]\nbuttons = \"never\"\n";
    let out = save(classic, &want, &base).expect("parses");
    assert!(out.contains("buttons = \"combine\""), "{out}");
    assert_eq!(load(&out).taskbar_buttons, "combine");
    let out = save(glass, &want, &base).expect("parses");
    assert!(!out.contains("buttons"), "{out}");
}

#[test]
fn speeds_are_tenths_and_leave_the_file_at_the_default() {
    let s = load(
        "[mouse]\nspeed = -0.5\nscroll_speed = 2.5\n[touchpad]\nspeed = 1\nscroll_speed = 0.5\n",
    );
    assert_eq!((s.mouse_speed, s.touchpad_speed), (-5, 10));
    assert_eq!((s.mouse_scroll_speed, s.touchpad_scroll_speed), (25, 5));
    let mut s = load("");
    s.touchpad_scroll_speed = 15;
    let out = saved("", &s);
    assert_eq!(out, "[touchpad]\nscroll_speed = 1.5\n");
    s.touchpad_scroll_speed = 10;
    assert!(!saved(&out, &s).contains("scroll_speed"));
}

const PROGRAMS: &str = "[[global_shortcuts]]\napp = \"t\"\nid = \"talk\"\ndescription = \"Hold to talk\"\nkeys = \"Pause\"\n\
    [[global_shortcuts]]\napp = \"t\"\nid = \"mute\"\nkeys = \"\"\n\
    [portal]\nshortcuts_denied = [\"n\"]\n";

fn p(app: &str, id: &str, desc: &str, keys: &str) -> ProgramShortcut {
    ProgramShortcut { app: app.into(), id: id.into(), description: desc.into(), keys: keys.into() }
}

#[test]
fn rows_run_binds_then_programs_then_denials() {
    let s = load(PROGRAMS);
    assert_eq!(s.programs, [p("t", "talk", "Hold to talk", "Pause"), p("t", "mute", "", "")]);
    assert_eq!(s.denied, ["n"]);
    let n = s.shortcuts.len();
    let program = |id: &str| Row::Program { app: "t".into(), id: id.into() };
    assert_eq!(rows(&s)[0], Row::Bind(s.shortcuts[0].clone()));
    assert_eq!(rows(&s)[n..], [program("talk"), program("mute"), Row::Denied("n".into())]);
}

#[test]
fn forgetting_a_program_drops_all_its_shortcuts_or_its_denial() {
    let mut s = load(PROGRAMS);
    let n = s.shortcuts.len();
    forget(&mut s, n + 1);
    assert!(s.programs.is_empty(), "both of t's go");
    forget(&mut s, n);
    assert!(s.denied.is_empty());
    let out = saved(PROGRAMS, &s);
    assert!(!out.contains("global_shortcuts"), "{out}");
    assert!(!out.contains("shortcuts_denied"), "{out}");
    assert!(!out.contains("[portal]"), "no bare header is left: {out}");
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
    assert_eq!(after.programs[..2], [p("t", "talk", "Hold to talk", "F9"), p("t", "mute", "", "")]);
    assert!(after.programs.iter().any(|e| e.app == "v" && e.keys == "F10"), "{out}");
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
    assert_eq!(keys_for(&d, "next-layout").as_deref(), Some("Shift+Left Alt"));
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
    assert!(out.contains("quiet_hours = [\"22:30\", \"06:00\"]"), "{out}");
    let off = Settings { quiet_hours: Vec::new(), ..s.clone() };
    let parsed = Config::parse(&save(&out, &off, &s).unwrap()).unwrap();
    assert!(parsed.notifications.quiet_hours.is_none());
    let same =
        Settings { quiet_hours: vec!["07:00".into(), "07:00".into()], ..Settings::default() };
    assert_eq!(
        validate(&same, &Settings::default()),
        Err("The quiet hours' From and To times must differ.".into())
    );
}

#[test]
fn apply_refuses_equal_dark_hours() {
    let s = Settings { dark_from: "08:00".into(), dark_to: "08:00".into(), ..Settings::default() };
    assert_eq!(
        validate(&s, &Settings::default()),
        Err("The dark hours must start and end at different times.".into())
    );
    let apart = Settings { dark_to: "20:00".into(), ..s };
    assert_eq!(validate(&apart, &Settings::default()), Ok(()));
}

#[test]
fn what_the_file_holds_wrong_does_not_block_apply() {
    for text in [
        "[notifications]\nquiet_hours = [\"07:00\", \"07:00\"]\n",
        "[night_light]\nfrom = \"7:00\"\nto = \"07:00\"\n",
        "[appearance]\ndark_from = \"07:00\"\ndark_to = \"07:00\"\n",
        "[[keybinds]]\nkeys = \"Super+foo\"\naction = \"lock\"\n",
        "[[keybinds]]\nkeys = \"Super+F9\"\naction = \"lokc\"\n",
        "[window_snapping]\nlayouts = [\"1|0\"]\n",
        "[[window_rules]]\nstate = \"maximized\"\n",
    ] {
        let s = load(text);
        assert!(validate(&s, &Settings::default()).is_err(), "{text} added here");
        let bell = Settings { bell: false, ..s.clone() };
        assert_eq!(validate(&bell, &s), Ok(()), "{text}");
        let out = save(text, &bell, &s).unwrap();
        assert!(out.starts_with(text) && out.contains("bell = false"), "{out}");
    }
}

#[test]
fn an_outputs_own_wallpaper_is_written_into_its_entry_and_its_comments_stay() {
    let text = "\
# mine
[[outputs]]
name = \"DP-1\"   # the desk monitor
mode = \"2560x1440\"
hdr_tweak = 3

# the end
";
    let base = load(text);
    assert!(base.output_wallpapers.is_empty());
    let mut want = base.clone();
    want.output_wallpapers = vec![
        crate::model::OutputWallpaper {
            name: "DP-1".into(),
            monitor: None,
            wallpaper: "/w/a.png".into(),
            position: "tile".into(),
        },
        crate::model::OutputWallpaper {
            name: "HDMI-A-1".into(),
            monitor: None,
            wallpaper: "reprise:tarn/dusk".into(),
            position: String::new(),
        },
    ];
    let saved = save(text, &want, &base).unwrap();
    assert!(
        saved.starts_with("# mine\n[[outputs]]\nname = \"DP-1\"   # the desk monitor\n"),
        "{saved}"
    );
    assert!(saved.contains("hdr_tweak = 3"), "an unknown key stays: {saved}");
    assert!(saved.contains("wallpaper = \"/w/a.png\"\nwallpaper_position = \"tile\""), "{saved}");
    assert_eq!(load(&saved).output_wallpapers, want.output_wallpapers, "{saved}");
    let c = repriseconf::config::Config::parse(&saved.replace("hdr_tweak = 3\n", "")).unwrap();
    assert_eq!(
        c.wallpaper.outputs[1].image.as_deref(),
        Some(std::path::Path::new("reprise:tarn/dusk"))
    );
    assert_eq!(c.outputs[0].mode.map(|m| m.width), Some(2560));

    let applied = load(&saved);
    let mut back = applied.clone();
    back.output_wallpapers.clear();
    let cleared = save(&saved, &back, &applied).unwrap();
    assert!(!cleared.contains("wallpaper"), "{cleared}");
    assert!(!cleared.contains("HDMI-A-1"), "an entry left with its name alone goes: {cleared}");
    assert_eq!(cleared, text);
}

#[test]
fn an_output_without_an_entry_gets_none_for_a_key_it_drops() {
    let base = Settings {
        output_wallpapers: vec![crate::model::OutputWallpaper {
            name: "DP-2".into(),
            monitor: None,
            wallpaper: "/w/a.png".into(),
            position: String::new(),
        }],
        ..load("")
    };
    let want = Settings { output_wallpapers: Vec::new(), ..base.clone() };
    assert_eq!(save("", &want, &base).unwrap(), "");
}

#[test]
fn validate_names_the_window_rule_without_an_app_id() {
    use crate::windowrules::Rule;
    let rule = |app_id: &str| Rule { app_id: app_id.into(), ..Rule::default() };
    let s = Settings { window_rules: vec![rule("foot"), rule("  ")], ..Settings::default() };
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
    let restore = |text: &str| Config::parse(text).unwrap().accessibility.high_contrast_restore;
    let other = Settings { wallpaper: "/tmp/a.png".into(), ..base.clone() };
    assert!(
        restore(&save(on, &other, &base).unwrap()).is_some(),
        "a save that leaves the look keeps it"
    );
    let brick = Settings { color_scheme: "Brick".into(), ..base.clone() };
    let out = save(on, &brick, &base).unwrap();
    assert_eq!(restore(&out), None, "{out}");
    assert!(!out.contains("high_contrast_restore"), "{out}");
    assert!(out.contains("high_contrast_scheme"), "{out}");
    let back = Settings { color_scheme: "High Contrast #1".into(), ..brick.clone() };
    assert_eq!(restore(&save(&out, &back, &brick).unwrap()), None);
}

#[test]
fn delete_on_a_bind_paired_with_a_removed_default_drops_the_bind_and_keeps_the_default_off() {
    let mut s = load("");
    let e = (s.shortcuts.iter()).position(|b| b.keys == "Super+e").unwrap();
    forget(&mut s, e);
    s.shortcuts.push(Shortcut::new("Super+F9", "explorer", ""));
    let mut back = load(&saved("", &s));
    assert_eq!(back.shortcuts[e].keys, "Super+F9");
    assert_eq!(back.shortcuts[e].stands_for, Some("Super+e"));

    forget(&mut back, e);
    assert_eq!(back.shortcuts[e], Shortcut::new("Super+e", "none", ""));
    assert!(!back.shortcuts.iter().any(|b| b.keys == "Super+F9"));
    forget(&mut back, e);
    assert_eq!(back.shortcuts, default_shortcuts());
}
