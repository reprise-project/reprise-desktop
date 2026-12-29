use super::desktop::{
    DESKTOP_MOTION_NOTE, DESKTOP_NAMES, FLIP_NOTE, OVERVIEW_NOTE, REVEAL_CONTROLS, SEARCH_NOTE,
    SLIDE_MOTION_NOTE, TASKBAR_HEIGHT_NOTE, flip_note, follow_bar_size, follow_contents,
    motion_note, overview_note, search_note, slide_motion_text,
};
use super::system::{
    CLIPBOARD_HISTORY, QUALITY_VALUE, REMOTE_BORDER, REMOTE_ENCODER, REMOTE_FRAME_RATE,
    REMOTE_LOCK_GRACE, REMOTE_LOCK_ON_LEAVE, REMOTE_PORT, REMOTE_QUALITY, REMOTE_SCREEN_LOCK,
    REMOTE_SCREEN_NOTE, REMOTE_SCREEN_SHOW, REMOTE_SECOND_JOIN, REMOTE_SECOND_REPLACE,
    SESSION_EXCLUDE, SOUND_CONTROLS, TERMINAL_APPS, clipboard_label, follow_lock, follow_screen,
    locker_note,
};
use super::{
    BOUNCE_DELAY, DEBUG_IN_CAPTURES, DOUBLE_CLICK, KB_ADD, KB_CAPS, KB_COMPOSE, KB_DOWN,
    KB_LATIN_NOTE, KB_LAYOUTS, KB_OPTIONS_NOTE, KB_REMOVE, KB_SWITCH_NOTE, KB_UP, KELVIN, MK_ACCEL,
    MK_SPEED, POINTER_SPEED, PRIVACY_LOCATION, SCROLL_SPEED, SHM_GPU_COPY, SHM_GPU_COPY_WHY,
    SLOW_DELAY, Steps, THUMBS_MB, TRAY_CUSTOMIZE, WATER, WATER_STYLE, speed_text,
};
use crate::capturepage as cap;
use crate::notifypage::{QUIET, QUIET_DEFAULT, QUIET_TIMES};
use crate::registry::Page;
use reprisebus::locale::Keyboard;
use repriseconf::config::ShotScreen;
use repriseconf::fields::Field;
use repriseconf::{Key, Lens, lens};
use reprisefs::xkb::{Layout, MAX_LAYOUTS};
use reprisekit::controls::combo;
use reprisekit::controls::form::{Control, Form};
use reprisekit::controls::listbox::ListBox;
use reprisekit::controls::propsheet::PropSheet;
use reprisekit::text::escape_mnemonic;
use reprisekit::textedit::TextEdit;
use reprisekit::theme::Color;

use crate::model::{
    CAPS_LOCK, COMPOSE_KEY, DESKTOPS_DEFAULT, FIELDS, REMOTE_QUALITIES, Settings, Shortcut,
    WATER_STYLES, XkbPick, and_list, keys_for, remote_quality_row,
};
use reprisekit::tr;

pub(super) enum Bind {
    /// Shown and read as a control named after this setting is.
    As(&'static str),
    /// The page shows and reads these settings on its own.
    Own(&'static [&'static str]),
    /// A combo that keeps the row its page picked while it is greyed.
    Choice(Lens<Settings, String>),
    /// Minutes over a field in seconds; part of a minute shows as a whole one, so only 0 reads as
    /// off.
    Minutes(Lens<Settings, i64>),
    /// A drop-down owning part of an xkb options field: its row's id replaces the others it owns.
    XkbOption(Lens<Settings, String>, &'static XkbPick),
    /// Ticked is more than one desktop. Unticking writes 1; ticking writes the count the up-down
    /// shows.
    UseDesktops(Lens<Settings, i64>),
    /// Unticked is "off"; ticking takes the style the combo shows.
    Water(Lens<Settings, String>),
    WaterStyle(Lens<Settings, String>),
    /// One desktop shows the default count, so ticking the check box starts from it.
    Desktops(Lens<Settings, i64>),
    Radio(Lens<Settings, String>, &'static str),
    /// The field holds the first value when ticked, the second when not.
    Switch(Lens<Settings, String>, &'static str, &'static str),
    Steps(Lens<Settings, i64>, Steps),
    Quality(Lens<Settings, String>),
    /// The interface's own row stands for the empty string.
    Scheme(Lens<Settings, String>, &'static str),
    /// The last row, Custom, stands for `Settings::glass_custom`.
    GlassColor(Lens<Settings, String>),
    /// The first row stands for any name but a High Contrast scheme's, and keeps that name.
    Contrast(Lens<Settings, String>),
    /// "#RRGGBB". Empty shows the desktop colour the look gives and stays empty while the button
    /// still shows it, so an untouched button writes nothing.
    Hex(Lens<Settings, String>),
    Icon(Lens<Settings, Vec<String>>, &'static str),
    /// Apart by commas; an empty entry is kept.
    Names(Lens<Settings, Vec<String>>),
    /// App ids apart by commas; an empty entry is dropped.
    Ids(Lens<Settings, Vec<String>>),
    /// Ticked while the list holds the name.
    Member(Lens<Settings, Vec<String>>, &'static str),
    /// Unticking empties the list; ticking takes the times the page's fields show.
    Quiet(Lens<Settings, Vec<String>>),
    /// Entry `i`, or [`QUIET_DEFAULT`]'s while the list is off; a change writes only while it is
    /// on.
    QuietTime(Lens<Settings, Vec<String>>, usize),
}

/// The controls that are not named after the one setting they show and read by their kind.
pub(super) fn binds() -> Vec<(&'static str, Bind)> {
    vec![
        (crate::backgroundpage::EXTENSIONS, Bind::As("hide_extensions")),
        (crate::defaultspage::DRIVE_INSERT, Bind::As("drive_insert")),
        (crate::defaultspage::SCRIPT_OPEN, Bind::As("script_open")),
        (crate::defaultspage::CONFIRM_SCRIPTS, Bind::As("confirm_scripts")),
        (crate::defaultspage::SCRIPT_END, Bind::As("script_terminal")),
        (
            cap::SCREEN,
            Bind::Switch(
                lens!(screenshot_screen),
                ShotScreen::Pointer.name(),
                ShotScreen::All.name(),
            ),
        ),
        (cap::JPG_QUALITY, Bind::Steps(lens!(screenshot_jpg_quality), Steps::percent_from(1))),
        (cap::JXL_QUALITY, Bind::Steps(lens!(screenshot_jxl_quality), Steps::percent_from(1))),
        (cap::QUALITY, Bind::Steps(lens!(recording_quality), Steps::percent_from(1))),
        (TERMINAL_APPS[1], Bind::Ids(lens!(clipboard_terminal_apps))),
        (
            crate::appearancepage::CLASSIC_SCHEME,
            Bind::Scheme(lens!(color_scheme), crate::appearancepage::classic_default()),
        ),
        (
            crate::appearancepage::BLUE_SCHEME,
            Bind::Scheme(lens!(color_scheme), reprisekit::blue::Variant::default().name()),
        ),
        (crate::appearancepage::GLASS_COLOR, Bind::GlassColor(lens!(glass_color))),
        (crate::appearancepage::CONTRAST, Bind::Contrast(lens!(color_scheme))),
        (
            crate::appearancepage::DARK_SCHEME,
            Bind::Scheme(lens!(dark_color_scheme), repriseconf::config::CLASSIC_DARK_SCHEME),
        ),
        ("glass_intensity", Bind::Steps(lens!(glass_intensity), Steps::percent_from(0))),
        ("glass_blur", Bind::Steps(lens!(glass_blur), Steps::percent_from(1))),
        ("glass_orb_glow", Bind::Steps(lens!(glass_orb_glow), Steps::percent_from(0))),
        ("background", Bind::Hex(lens!(background))),
        ("documents", Bind::Icon(lens!(system_icons), "documents")),
        ("computer", Bind::Icon(lens!(system_icons), "computer")),
        ("home", Bind::Icon(lens!(system_icons), "home")),
        ("widget_clock", Bind::Member(lens!(desktop_widgets), "clock")),
        ("widget_calendar", Bind::Member(lens!(desktop_widgets), "calendar")),
        ("widget_meter", Bind::Member(lens!(desktop_widgets), "meter")),
        ("sm_place_documents", Bind::Member(lens!(startmenu_places), "documents")),
        ("sm_place_pictures", Bind::Member(lens!(startmenu_places), "pictures")),
        ("sm_place_music", Bind::Member(lens!(startmenu_places), "music")),
        ("sm_place_computer", Bind::Member(lens!(startmenu_places), "computer")),
        ("sm_place_control_panel", Bind::Member(lens!(startmenu_places), "control-panel")),
        ("sm_place_printers", Bind::Member(lens!(startmenu_places), "printers")),
        ("sm_place_run", Bind::Member(lens!(startmenu_places), "run")),
        (crate::menupage::PROGRAMS, Bind::As("startmenu_programs")),
        ("use_desktops", Bind::UseDesktops(lens!(desktops))),
        ("desktops", Bind::Desktops(lens!(desktops))),
        (DESKTOP_NAMES, Bind::Names(lens!(desktop_names))),
        (SESSION_EXCLUDE[1], Bind::Ids(lens!(session_exclude))),
        (QUIET, Bind::Quiet(lens!(quiet_hours))),
        (QUIET_TIMES[1], Bind::QuietTime(lens!(quiet_hours), 0)),
        (QUIET_TIMES[3], Bind::QuietTime(lens!(quiet_hours), 1)),
        (SOUND_CONTROLS[1], Bind::Choice(lens!(sound_theme))),
        (PRIVACY_LOCATION, Bind::As("location")),
        (WATER, Bind::Water(lens!(wallpaper_water))),
        (WATER_STYLE, Bind::WaterStyle(lens!(wallpaper_water))),
        (crate::magnifierpage::REDUCE_MOTION, Bind::As("reduce_motion")),
        ("double_click_ms", Bind::Steps(lens!(double_click_ms), DOUBLE_CLICK)),
        (KB_COMPOSE, Bind::XkbOption(lens!(kb_options), &COMPOSE_KEY)),
        (KB_CAPS, Bind::XkbOption(lens!(kb_options), &CAPS_LOCK)),
        ("lock_after", Bind::Minutes(lens!(lock_after))),
        (REMOTE_PORT, Bind::As("remote_port")),
        (REMOTE_QUALITY, Bind::Quality(lens!(remote_quality))),
        (REMOTE_FRAME_RATE, Bind::As("remote_frame_rate")),
        (REMOTE_ENCODER, Bind::As("remote_encoder")),
        (REMOTE_LOCK_ON_LEAVE, Bind::As("remote_lock_on_leave")),
        (REMOTE_LOCK_GRACE, Bind::As("remote_lock_grace_s")),
        (REMOTE_BORDER, Bind::As("remote_capture_border")),
        (REMOTE_SCREEN_SHOW, Bind::Radio(lens!(remote_laptop_screen), "show")),
        (REMOTE_SCREEN_LOCK, Bind::Radio(lens!(remote_laptop_screen), "lock")),
        (REMOTE_SECOND_JOIN, Bind::Radio(lens!(remote_second_client), "join")),
        (REMOTE_SECOND_REPLACE, Bind::Radio(lens!(remote_second_client), "replace")),
        ("mouse_speed", Bind::Steps(lens!(mouse_speed), POINTER_SPEED)),
        ("mouse_scroll_speed", Bind::Steps(lens!(mouse_scroll_speed), SCROLL_SPEED)),
        ("touchpad_speed", Bind::Steps(lens!(touchpad_speed), POINTER_SPEED)),
        ("touchpad_scroll_speed", Bind::Steps(lens!(touchpad_scroll_speed), SCROLL_SPEED)),
        ("nl_temperature", Bind::Steps(lens!(nl_temperature), KELVIN)),
        ("nl_sun", Bind::Radio(lens!(nl_schedule), "sun")),
        ("nl_fixed", Bind::Radio(lens!(nl_schedule), "fixed")),
        ("slow_keys_delay", Bind::Steps(lens!(slow_keys_delay), SLOW_DELAY)),
        ("bounce_keys_delay", Bind::Steps(lens!(bounce_keys_delay), BOUNCE_DELAY)),
        (
            "color_filter_intensity",
            Bind::Steps(lens!(color_filter_intensity), Steps::percent_from(0)),
        ),
        ("magnifier_follow", Bind::Switch(lens!(magnifier_follow), "pointer+focus", "pointer")),
        ("mouse_keys_speed", Bind::Steps(lens!(mouse_keys_speed), MK_SPEED)),
        ("mouse_keys_acceleration", Bind::Steps(lens!(mouse_keys_acceleration), MK_ACCEL)),
        // The rows the format, rate mode and audio codec swap: Restore Defaults takes every one.
        (
            cap::STATUS,
            Bind::Own(&[
                "screenshot_png_compression",
                "screenshot_jpg_quality",
                "screenshot_jxl_lossless",
                "screenshot_jxl_quality",
                "screenshot_jxl_effort",
                "recording_quality",
                "recording_bitrate",
                "recording_audio_bitrate",
                "recording_audio_vbr",
                "recording_flac_compression",
            ]),
        ),
        (KB_LAYOUTS, Bind::Own(&["kb_layout", "kb_variant"])),
        (
            crate::backgroundpage::WALLPAPER,
            Bind::Own(&["wallpaper", "slideshow", "wallpaper_desktops"]),
        ),
        (
            crate::saverpage::SAVER,
            Bind::Own(&[
                "saver",
                "saver_folder",
                "saver_cycle",
                "saver_speed",
                "saver_stars",
                "saver_shapes",
                "saver_photo_seconds",
            ]),
        ),
        (crate::saverpage::WAIT, Bind::Own(&["blank_after"])),
        // The box holds the bar's height or its width: Restore Defaults takes both.
        (TASKBAR_HEIGHT_NOTE, Bind::Own(&["taskbar_height", "taskbar_side_width"])),
        (crate::saverpage::AWAY, Bind::Own(&["away_device"])),
        (crate::defaultspage::TERMINAL, Bind::Own(&["terminal"])),
        (crate::defaultspage::TERMINAL_ARGS, Bind::Own(&["terminal"])),
        (crate::notifypage::PROGRAMS, Bind::Own(&["notify_no_balloons", "notify_no_sounds"])),
        (crate::clipaccess::LIST, Bind::Own(&["clipboard_trusted"])),
        (super::PASSWORD_PROMPTS, Bind::Own(&["focus_prompts"])),
        (crate::providerpage::LIST, Bind::Own(&["launcher_providers", "launcher_providers_off"])),
    ]
}

fn hhmm(s: &str) -> (u32, u32) {
    s.split_once(':')
        .and_then(|(h, m)| Some((h.trim().parse().ok()?, m.trim().parse().ok()?)))
        .filter(|&(h, m)| h < 24 && m < 60)
        .unwrap_or((0, 0))
}

fn percent(tenths: i64) -> String {
    tr!("percent", n = (tenths * 10).to_string())
}

/// An id of its family that `pick` lacks shows as itself after its rows.
fn show_xkb_option(c: &mut combo::Combo, pick: &XkbPick, options: &str) {
    let want = pick.get(options);
    c.select_or_add(pick.rows.iter().position(|(v, _)| *v == want), want);
}

impl Bind {
    /// The settings the control moves.
    pub(super) fn moves(&self) -> Vec<&'static str> {
        match self {
            Bind::As(name) => vec![name],
            Bind::Own(names) => names.to_vec(),
            Bind::Choice(at)
            | Bind::XkbOption(at, _)
            | Bind::Water(at)
            | Bind::WaterStyle(at)
            | Bind::Radio(at, _)
            | Bind::Switch(at, _, _)
            | Bind::Quality(at)
            | Bind::Scheme(at, _)
            | Bind::GlassColor(at)
            | Bind::Contrast(at)
            | Bind::Hex(at) => vec![at.name],
            Bind::Minutes(at) | Bind::UseDesktops(at) | Bind::Desktops(at) | Bind::Steps(at, _) => {
                vec![at.name]
            }
            Bind::Icon(at, _)
            | Bind::Names(at)
            | Bind::Ids(at)
            | Bind::Member(at, _)
            | Bind::Quiet(at)
            | Bind::QuietTime(at, _) => vec![at.name],
        }
    }

    fn list(&self, text: &str) -> Vec<String> {
        let mut list = names(text);
        if matches!(self, Bind::Ids(..)) {
            list.retain(|n| !n.is_empty());
        }
        list
    }
}

/// Without a row in `binds` a control moves the setting it is named after, if there is one.
pub(super) fn moved_by(binds: &[(&str, Bind)], id: &'static str) -> Vec<&'static str> {
    binds.iter().find(|(b, _)| *b == id).map_or_else(|| vec![id], |(_, b)| b.moves())
}

pub fn keys_of(form: &Form) -> Vec<Key> {
    let binds = binds();
    let moved: Vec<&str> = form.items.iter().flat_map(|i| moved_by(&binds, i.id)).collect();
    (FIELDS.iter()).filter(|f| moved.contains(&f.name())).map(|f| *f.key()).collect()
}

/// The labels of the controls on page `p` that write `keys`, each once. A key without a labelled
/// control reads `table.name`.
pub fn key_labels(p: Page, keys: &[Key]) -> Vec<String> {
    let binds = binds();
    let tree = [crate::startmenu::STARTMENU, crate::startmenu::CHANGES];
    let mut out: Vec<String> = Vec::new();
    for k in keys {
        let name = FIELDS.iter().find(|f| f.key() == k).map(|f| f.name());
        let writes = |id| match name {
            Some(name) => moved_by(&binds, id).contains(&name),
            None => id == crate::menupage::TREE && tree.contains(k),
        };
        let mut names: Vec<String> = (p.terms().iter())
            .filter(|(id, _)| writes(id))
            .filter_map(|(id, _)| p.control_label(id))
            .map(str::to_string)
            .collect();
        if names.is_empty() {
            names.push(match k.table {
                _ if *k == crate::model::KEYBINDS => tr!("pages-input-shortcuts"),
                "" => k.name.to_string(),
                t => format!("{t}.{}", k.name),
            });
        }
        for n in names {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

/// An edit whose text already holds its value keeps its caret; the rest are rebuilt, so never call
/// it on a keystroke.
pub fn write(sheet: &mut PropSheet, s: &Settings, reg: &[Layout], system: &[(String, String)]) {
    fill_layouts(sheet, s, reg, system, None);
    crate::menupage::fill(&mut sheet.pages[Page::StartMenu.index()], &s.startmenu);
    crate::rulespage::fill(&mut sheet.pages[Page::WindowRules.index()], &s.window_rules, None);
    write_forms(sheet, s);
    follow(sheet, s);
}

pub fn write_forms(sheet: &mut PropSheet, s: &Settings) {
    for page in &mut sheet.pages {
        write_form(page, s);
    }
}

pub fn write_form(form: &mut Form, s: &Settings) {
    let binds = binds();
    for item in &mut form.items {
        let c = &mut item.control;
        match binds.iter().find(|(id, _)| *id == item.id) {
            None => write_named(item.id, c, s),
            Some((_, Bind::As(name))) => write_named(name, c, s),
            Some((_, b)) => write_bound(b, c, s),
        }
    }
}

fn show_text(edit: &mut TextEdit, first: &mut std::cell::Cell<usize>, text: String) {
    *edit = TextEdit::new(text, false);
    first.set(0);
}

fn write_named(name: &str, c: &mut Control, s: &Settings) {
    let Some(field) = FIELDS.iter().find(|f| f.name() == name) else {
        return;
    };
    match (field, c) {
        (
            Field::Text(_, at) | Field::List(_, at) | Field::Words(_, at),
            Control::Edit { edit, first, .. },
        ) if edit.text() != *at.get(s) => show_text(edit, first, at.get(s).clone()),
        // A value the list lacks (a theme that went away) joins it rather than being dropped.
        (Field::Text(_, at), Control::Combo(c)) => c.select_value(at.get(s)),
        (Field::Int(_, at), Control::Combo(c)) => c.select_value(&at.get(s).to_string()),
        (Field::Int(_, at), Control::UpDown(u)) => {
            u.set(*at.get(s) as i32);
        }
        (Field::Flag(_, at), Control::Check { checked, .. }) => *checked = *at.get(s),
        (Field::Text(_, at), Control::Time(tf)) => {
            let (h, m) = hhmm(at.get(s));
            tf.set(h, m, 0);
        }
        // The second row stands for true.
        (Field::Flag(_, at), Control::Combo(c)) => c.selected = usize::from(*at.get(s)),
        _ => {}
    }
}

fn write_bound(b: &Bind, c: &mut Control, s: &Settings) {
    match (b, c) {
        (Bind::Names(at) | Bind::Ids(at), Control::Edit { edit, first, .. })
            if b.list(edit.text()) != *at.get(s) =>
        {
            show_text(edit, first, at.get(s).join(", "))
        }
        (Bind::Minutes(at), Control::UpDown(u)) => {
            u.set(minutes(*at.get(s)).min(i32::MAX.into()) as i32);
        }
        (Bind::Choice(at), Control::Combo(c)) if c.enabled => {
            // A value the list lacks (a theme that went away) joins it rather than being
            // dropped. A greyed list keeps the row its page picked.
            c.select_value(at.get(s));
        }
        (Bind::XkbOption(at, pick), Control::Combo(c)) => show_xkb_option(c, pick, at.get(s)),
        (Bind::UseDesktops(at), Control::Check { checked, .. }) => *checked = *at.get(s) > 1,
        (Bind::Water(at), Control::Check { checked, .. }) => *checked = at.get(s) != "off",
        (Bind::WaterStyle(at), Control::Combo(c)) => {
            if let Some(i) = WATER_STYLES.iter().position(|(v, _)| v == at.get(s)) {
                c.selected = i;
            }
        }
        (Bind::Desktops(at), Control::UpDown(u)) => {
            let n = match *at.get(s) {
                n if n > 1 => n,
                _ => DESKTOPS_DEFAULT,
            };
            u.set(n as i32);
        }
        (Bind::Radio(at, value), Control::Radio { checked, .. }) => {
            *checked = at.get(s) == value;
        }
        (Bind::Switch(at, on, _), Control::Check { checked, .. }) => {
            *checked = at.get(s) == on;
        }
        (Bind::Steps(at, steps), Control::TrackBar(t)) => {
            t.set(steps.pos(*at.get(s)));
        }
        (Bind::Quality(at), Control::TrackBar(t)) => {
            t.set(remote_quality_row(at.get(s)));
        }
        (Bind::Scheme(at, own), Control::Combo(c)) => {
            let want = match at.get(s).as_str() {
                "" => *own,
                v => v,
            };
            // A name the list lacks (another interface's) shows as itself.
            c.select_value(want);
        }
        (Bind::GlassColor(at), Control::Combo(c)) => {
            if let Some(custom) = c.items.last_mut() {
                custom.swatch = Color::parse(&s.glass_custom);
            }
            c.selected = crate::appearancepage::glass_row(at.get(s), c.items.len());
        }
        (Bind::Contrast(at), Control::Combo(c)) => {
            c.selected = crate::appearancepage::contrast_row(at.get(s));
        }
        (Bind::Hex(at), Control::Color(b)) => {
            b.color = Color::parse(at.get(s))
                .unwrap_or_else(|| crate::appearancepage::theme(s).colors.background);
        }
        (Bind::Icon(at, name) | Bind::Member(at, name), Control::Check { checked, .. }) => {
            *checked = at.get(s).iter().any(|n| n == name);
        }
        (Bind::Quiet(at), Control::Check { checked, .. }) => *checked = at.get(s).len() == 2,
        (Bind::QuietTime(at, i), Control::Time(tf)) => {
            let (h, m) = match &at.get(s)[..] {
                [from, to] => hhmm([from, to][*i]),
                _ => hhmm(QUIET_DEFAULT[*i]),
            };
            tf.set(h, m, 0);
        }
        _ => {}
    }
}

/// `seconds` in minutes, a part of one as a whole one.
pub fn minutes(seconds: i64) -> i64 {
    seconds / 60 + i64::from(seconds % 60 > 0)
}

fn glass(s: &Settings) -> bool {
    s.interface == "glass"
}

fn moving(s: &Settings) -> bool {
    !s.reduce_motion
}

fn many(s: &Settings) -> bool {
    s.desktops > 1
}

fn thumbnails(s: &Settings) -> bool {
    s.switcher_style == "thumbnails"
}

type Lit = fn(&Settings) -> bool;

/// Controls lit only while their row says so; an id stands in one row.
const GREYED: &[(Page, &[&str], Lit)] = &[
    (Page::Switcher, &["switcher_preview"], |s| !thumbnails(s)),
    (Page::Switcher, &["switcher_size"], thumbnails),
    (Page::Switcher, &["switcher_flip"], glass),
    (Page::WindowBehavior, &["snap_bar", "snap_distance"], |s| s.snap_enabled),
    (
        Page::VirtualDesktops,
        &[DESKTOP_NAMES, "desktop_names_note", "desktops", "wheel_on_desktop"],
        many,
    ),
    (Page::VirtualDesktops, &["pager_mark"], |s| many(s) && glass(s)),
    (Page::VirtualDesktops, &["desktop_animation"], |s| many(s) && moving(s)),
    (Page::VirtualDesktops, &["desktop_animation_ms"], |s| {
        many(s) && moving(s) && s.desktop_animation != "none"
    }),
    (Page::FontsAndIcons, &["font_subpixel", "font_contrast"], |s| s.font_antialias),
    (Page::NightLight, &["nl_temperature", "nl_sun", "nl_fixed"], |s| s.nl_enabled),
    (Page::NightLight, &["nl_from", "nl_to"], |s| s.nl_enabled && s.nl_schedule == "fixed"),
    (
        Page::Touchpad,
        &[
            "gestures_enabled",
            "disable_with_mouse",
            "touchpad_speed",
            "touchpad_accel",
            "disable_while_typing",
            "tap_to_click",
            "touchpad_left_handed",
            "click_method",
            "two_finger_scroll",
            "touchpad_scroll_speed",
            "touchpad_natural",
        ],
        |s| s.touchpad_enabled,
    ),
    (Page::Touchpad, &["two_finger_tap_right_click"], |s| s.touchpad_enabled && s.tap_to_click),
    (Page::Touchpad, &["gesture_fingers"], |s| s.touchpad_enabled && s.gestures_enabled),
    (Page::Keyboard, &["repeat_delay"], |s| s.repeat_rate > 0),
    (Page::TextKeys, &["sticky_lock", "sticky_two_keys_off"], |s| s.sticky_keys),
    (Page::TextKeys, &["slow_keys_delay"], |s| s.slow_keys),
    (Page::TextKeys, &["bounce_keys_delay"], |s| s.bounce_keys),
    (
        Page::PointerAlerts,
        &["mouse_keys_num_lock", "mouse_keys_speed", "mouse_keys_acceleration"],
        |s| s.mouse_keys,
    ),
    (
        Page::Effects,
        &[
            "window_animation",
            "hover_fade",
            "session_fade",
            "logon_animation",
            "peek_fade",
            "tooltip_fade",
            "preview_fade",
            "switcher_fade",
            "minimize_animation",
            "task_button_slide",
            "switcher_glide",
            "menu_animation",
        ],
        moving,
    ),
    (Page::Effects, &["menu_fade_ms"], |s| moving(s) && s.menu_animation != "none"),
    (Page::Effects, &["window_open_ms", "window_close_ms"], |s| moving(s) && s.window_animation),
    (Page::Effects, &["hover_in_ms", "hover_out_ms"], |s| moving(s) && s.hover_fade),
    (Page::Background, &["desktop_thumbnails"], |s| s.desktop_icons),
    (Page::Notifications, &QUIET_TIMES, |s| s.quiet_hours.len() == 2),
    (Page::Notifications, &["glass_notification_style"], glass),
    (Page::Taskbar, &REVEAL_CONTROLS, |s| s.taskbar_auto_hide),
    (Page::Taskbar, &[TRAY_CUSTOMIZE], |s| s.taskbar_tray_overflow),
    (Page::Taskbar, &["taskbar_per_monitor"], |s| s.taskbar_all_displays),
    (Page::Taskbar, &["taskbar_slide"], moving),
    (Page::Taskbar, &["previews_fps"], |s| {
        s.preview_taskbar || s.switcher_preview || thumbnails(s)
    }),
    (Page::Taskbar, &["glass_orb_glow", "taskbar_small_icons"], glass),
    (Page::Privacy, &TERMINAL_APPS, |s| s.clipboard_history),
    (Page::Startup, &SESSION_EXCLUDE, |s| s.session_restore),
    (Page::Advanced, &[DEBUG_IN_CAPTURES], |s| s.debug_overlay),
    (Page::Advanced, &[THUMBS_MB], |s| s.thumbnail_cache),
];

/// Greys and refills the controls that follow another's value.
pub fn follow(sheet: &mut PropSheet, s: &Settings) {
    crate::appearancepage::follow(sheet, s);
    crate::backgroundpage::follow(&mut sheet.pages[Page::Background.index()], s);
    crate::saverpage::follow(&mut sheet.pages[Page::ScreenSaverLock.index()], s);
    cap::follow(sheet, s);
    follow_bar_size(&mut sheet.pages[Page::Taskbar.index()], s);
    for (page, ids, lit) in GREYED {
        for id in *ids {
            sheet.pages[page.index()].set_enabled(id, lit(s));
        }
    }
    let dp = &mut sheet.pages[Page::VirtualDesktops.index()];
    dp.set_text(DESKTOP_MOTION_NOTE, &if moving(s) { String::new() } else { motion_note() });
    let nl = &mut sheet.pages[Page::NightLight.index()];
    nl.set_text("nl_temp_value", &tr!("pages-bind-kelvin", n = s.nl_temperature.to_string()));
    let kb = &mut sheet.pages[Page::Keyboard.index()];
    for (id, pick) in [(KB_COMPOSE, &COMPOSE_KEY), (KB_CAPS, &CAPS_LOCK)] {
        if let Some(c) = kb.combo_mut(id) {
            show_xkb_option(c, pick, &s.kb_options);
        }
    }
    let note = options_note(kb, s);
    kb.set_lines(KB_OPTIONS_NOTE, &[note]);
    // A drop-down's pick rewrites the options the edit shows; typing there leaves them equal.
    if let Some(Control::Edit { edit, first, .. }) = kb.control_mut("kb_options")
        && edit.text() != s.kb_options
    {
        *edit = TextEdit::new(s.kb_options.clone(), false);
        first.set(0);
    }
    let mouse = &mut sheet.pages[Page::Mouse.index()];
    mouse.set_text("double_click_value", &tr!("pages-bind-ms", n = s.double_click_ms.to_string()));
    mouse.set_text("mouse_scroll_value", &percent(s.mouse_scroll_speed));
    mouse.set_text("mouse_speed_value", &speed_text(s.mouse_speed));
    let pad = &mut sheet.pages[Page::Touchpad.index()];
    pad.set_text("touchpad_scroll_value", &percent(s.touchpad_scroll_speed));
    pad.set_text("touchpad_speed_value", &speed_text(s.touchpad_speed));
    let ax = &mut sheet.pages[Page::TextKeys.index()];
    let seconds = |tenths: i64| tr!("pages-bind-seconds", n = tenths as f64 / 10.0);
    ax.set_text("slow_delay_value", &seconds(s.slow_keys_delay));
    ax.set_text("bounce_delay_value", &seconds(s.bounce_keys_delay));
    let vision = &mut sheet.pages[Page::MagnifierFilters.index()];
    crate::magnifierpage::follow(vision, s);
    vision.set_check(crate::magnifierpage::REDUCE_MOTION, s.reduce_motion);
    sheet.pages[Page::Effects.index()].set_check("reduce_motion", s.reduce_motion);
    let np = &mut sheet.pages[Page::Notifications.index()];
    let note = match glass(s) {
        true => String::new(),
        false => tr!("pages-system-only-glass-draws-balloons-in-a"),
    };
    np.set_text(crate::notifypage::STYLE_NOTE, &note);
    follow_contents(&mut sheet.pages[Page::Search.index()], s.launcher_files);
    let tb = &mut sheet.pages[Page::Taskbar.index()];
    tb.set_text(SLIDE_MOTION_NOTE, &if moving(s) { String::new() } else { slide_motion_text() });
    let sized = tb.item("taskbar_height").is_some();
    let small_bar = crate::appearancepage::small_bar_height(s).filter(|_| sized);
    if let Some(u) = tb.spin_mut("taskbar_height") {
        u.set(small_bar.unwrap_or(s.taskbar_height as i32));
    }
    tb.set_enabled("taskbar_height", small_bar.is_none());
    crate::menupage::follow(sheet, s);
    let quality = (REMOTE_QUALITIES[remote_quality_row(&s.remote_quality)].1)();
    let rd = &mut sheet.pages[Page::RemoteDesktop.index()];
    rd.set_text(QUALITY_VALUE, &quality);
    let held = !s.power_locker.trim().is_empty();
    rd.set_text(REMOTE_SCREEN_NOTE, &if held { locker_note() } else { String::new() });
    follow_screen(rd);
    follow_lock(rd);
    let adv = &mut sheet.pages[Page::Advanced.index()];
    let here = reprisefs::gpucopy::here(s.display_gpu.as_deref());
    show_gpu_copy(adv, s.shm_gpu_copy, here);
    show_keys(sheet, &s.shortcuts);
    let count = s.layouts().len();
    let picked = layout_selection(sheet);
    // With no layouts of its own the list shows the system's, which an added one goes after.
    let listed =
        sheet.pages[Page::Keyboard.index()].list(KB_LAYOUTS).map_or(count, |list| list.items.len());
    let page = &mut sheet.pages[Page::Keyboard.index()];
    let lit = [
        (KB_ADD, listed < MAX_LAYOUTS),
        (KB_REMOVE, picked.is_some_and(|i| i < count)),
        (KB_UP, picked.is_some_and(|i| 0 < i && i < count)),
        (KB_DOWN, picked.is_some_and(|i| i + 1 < count)),
    ];
    let focused = page.focus().and_then(|f| page.items.get(f)).map(|i| i.id);
    for (id, on) in lit {
        page.set_enabled(id, on);
    }
    if lit.iter().any(|&(id, on)| !on && focused == Some(id)) {
        page.focus_id(KB_LAYOUTS);
    }
}

fn options_note(kb: &Form, s: &Settings) -> String {
    thread_local! {
        /// The last setup and its answer: this runs at every change on any page.
        static LAST: std::cell::RefCell<([String; 3], Vec<usize>)> = std::cell::RefCell::default();
    }
    let hint = || tr!("pages-input-options-hint");
    if COMPOSE_KEY.get(&s.kb_options).is_empty() || s.layouts().len() < 2 {
        return hint();
    }
    let setup = [&s.kb_layout, &s.kb_variant, &s.kb_options].map(String::clone);
    let taken = LAST.with_borrow_mut(|last| {
        if last.0 != setup {
            let [layouts, variants, options] = &setup;
            let taken = repriseapp::keyboard::without_compose(layouts, variants, options);
            *last = (setup, taken);
        }
        last.1.clone()
    });
    let Some(list) = kb.list(KB_LAYOUTS) else {
        return hint();
    };
    let names: Vec<String> = (taken.iter()).filter_map(|&k| list.items.get(k).cloned()).collect();
    match and_list(&names) {
        Some(layouts) => tr!("pages-bind-compose-key-differs", layouts = layouts),
        None => hint(),
    }
}

pub fn show_keys(sheet: &mut PropSheet, binds: &[Shortcut]) {
    let switch = keys_for(binds, "next-layout").map_or_else(
        || tr!("pages-bind-no-key-switches-them"),
        |k| tr!("pages-bind-key-switches-them", keys = k),
    );
    sheet.pages[Page::Keyboard.index()].set_text(KB_SWITCH_NOTE, &escape_mnemonic(&switch));
    crate::magnifierpage::show_keys(&mut sheet.pages[Page::MagnifierFilters.index()], binds);
    sheet.pages[Page::Search.index()].set_lines(SEARCH_NOTE, &[search_note(binds)]);
    let sp = &mut sheet.pages[Page::Switcher.index()];
    sp.set_text(FLIP_NOTE, &escape_mnemonic(&flip_note(binds)));
    sp.set_text(OVERVIEW_NOTE, &escape_mnemonic(&overview_note(binds)));
    if let Some(Control::Check { label, .. }) =
        sheet.pages[Page::Privacy.index()].control_mut(CLIPBOARD_HISTORY)
    {
        *label = clipboard_label(binds);
    }
    let note = cap::record_note(binds);
    sheet.pages[Page::ScreenCapture.index()].set_lines(cap::RECORD_NOTE, &[note]);
}

/// The layouts an empty `[keyboard] layout` gives, as (layout, variant): the first of `env`
/// (`XKB_DEFAULT_LAYOUT`), else those of localed, else "us".
pub fn system_layout(env: Option<&str>, localed: Option<&Keyboard>) -> Vec<(String, String)> {
    let first = env.and_then(|e| e.split(',').next()).map(str::trim);
    match (first.filter(|l| !l.is_empty()), localed) {
        (Some(l), _) => vec![(l.to_string(), String::new())],
        (None, Some(k)) => reprisefs::xkb::split(&k.layout, &k.variant),
        (None, None) => vec![("us".to_string(), String::new())],
    }
}

/// The Layouts list from `s`; with no layouts, a greyed row naming each of `system`, the
/// [`system_layout`] in use.
pub fn fill_layouts(
    sheet: &mut PropSheet,
    s: &Settings,
    reg: &[Layout],
    system: &[(String, String)],
    select: Option<usize>,
) {
    let layouts = s.layouts();
    let list = if layouts.is_empty() {
        let rows: Vec<String> = (system.iter())
            .map(|(l, v)| {
                let layout = reprisefs::xkb::describe(reg, l, v);
                tr!("pages-bind-system-default", name = layout.description.to_string())
            })
            .collect();
        let greyed = vec![true; rows.len()];
        let mut list = ListBox::new(rows, None);
        list.greyed = greyed;
        list
    } else {
        let keep = select.or(layout_selection(sheet));
        let rows: Vec<String> = (layouts.iter())
            .map(|(l, v)| reprisefs::xkb::describe(reg, l, v).description)
            .collect();
        let n = rows.len();
        ListBox::new(rows, keep.filter(|&i| i < n))
    };
    let latin =
        layouts.is_empty() || repriseapp::keyboard::types_latin(&s.kb_layout, &s.kb_variant);
    let page = &mut sheet.pages[Page::Keyboard.index()];
    let note = (!latin).then(|| tr!("pages-bind-no-latin"));
    page.set_lines(KB_LATIN_NOTE, note.as_slice());
    if let Some(l) = page.list_mut(KB_LAYOUTS) {
        *l = list;
    }
    follow(sheet, s);
}

pub fn layout_selection(sheet: &PropSheet) -> Option<usize> {
    sheet.pages[Page::Keyboard.index()].list(KB_LAYOUTS)?.selected
}

/// Pulls one control's value back into `s`; the app calls it only for a control that sent a
/// `form::Event::Changed`. An up-down clamps what the file held, so reading every control back
/// would rewrite keys the user never touched.
pub fn read_one(sheet: &PropSheet, id: &str, s: &mut Settings) {
    let bind = binds().into_iter().find(|(b, _)| *b == id).map(|(_, b)| b);
    for page in &sheet.pages {
        let Some(item) = page.item(id) else {
            continue;
        };
        match &bind {
            None => read_named(id, &item.control, s),
            Some(Bind::As(name)) => read_named(name, &item.control, s),
            Some(b) => read_bound(b, page, &item.control, s),
        }
    }
}

fn read_named(name: &str, c: &Control, s: &mut Settings) {
    let Some(field) = FIELDS.iter().find(|f| f.name() == name) else {
        return;
    };
    match (field, c) {
        (
            Field::Text(_, at) | Field::List(_, at) | Field::Words(_, at),
            Control::Edit { edit, .. },
        ) => *at.get_mut(s) = edit.text().to_string(),
        (Field::Text(_, at), Control::Combo(c)) => {
            if let Some(v) = c.items.get(c.selected) {
                *at.get_mut(s) = v.stands_for().to_string();
            }
        }
        (Field::Text(_, at), Control::Time(tf)) => {
            *at.get_mut(s) = format!("{:02}:{:02}", tf.h, tf.m)
        }
        (Field::Int(_, at), Control::Combo(c)) => {
            if let Some(v) = c.items.get(c.selected).and_then(|i| i.stands_for().parse().ok()) {
                *at.get_mut(s) = v;
            }
        }
        (Field::Int(_, at), Control::UpDown(u)) => *at.get_mut(s) = u.value() as i64,
        (Field::Flag(_, at), Control::Check { checked, .. }) => *at.get_mut(s) = *checked,
        (Field::Flag(_, at), Control::Combo(c)) => *at.get_mut(s) = c.selected == 1,
        _ => {}
    }
}

fn read_bound(b: &Bind, page: &Form, c: &Control, s: &mut Settings) {
    match (b, c) {
        (Bind::Names(at) | Bind::Ids(at), Control::Edit { edit, .. }) => {
            *at.get_mut(s) = b.list(edit.text())
        }
        (Bind::Minutes(at), Control::UpDown(u)) => *at.get_mut(s) = i64::from(u.value()) * 60,
        (Bind::Choice(at), Control::Combo(c)) => {
            if let Some(v) = c.items.get(c.selected) {
                *at.get_mut(s) = v.stands_for().to_string();
            }
        }
        (Bind::XkbOption(at, pick), Control::Combo(c)) => {
            let id = match pick.rows.get(c.selected) {
                Some((v, _)) => Some(v.to_string()),
                None => c.items.get(c.selected).map(|i| i.text.clone()),
            };
            if let Some(id) = id {
                *at.get_mut(s) = pick.set(at.get(s), &id);
            }
        }
        (Bind::UseDesktops(at), Control::Check { checked, .. }) => {
            *at.get_mut(s) = match page.spin("desktops") {
                Some(u) if *checked => u.value() as i64,
                _ if *checked => DESKTOPS_DEFAULT,
                _ => 1,
            }
        }
        (Bind::Water(at), Control::Check { checked, .. }) => {
            let style = page
                .item(WATER_STYLE)
                .and_then(|i| match &i.control {
                    Control::Combo(c) => WATER_STYLES.get(c.selected),
                    _ => None,
                })
                .map_or("calm", |(v, _)| *v);
            if !*checked {
                *at.get_mut(s) = "off".into();
            } else if at.get(s) == "off" {
                *at.get_mut(s) = style.into();
            }
        }
        (Bind::WaterStyle(at), Control::Combo(c)) => {
            if at.get(s) != "off"
                && let Some((v, _)) = WATER_STYLES.get(c.selected)
            {
                *at.get_mut(s) = v.to_string();
            }
        }
        (Bind::Desktops(at), Control::UpDown(u)) => *at.get_mut(s) = u.value() as i64,
        (Bind::Radio(at, value), Control::Radio { checked: true, .. }) => {
            *at.get_mut(s) = value.to_string()
        }
        (Bind::Switch(at, on, off), Control::Check { checked, .. }) => {
            *at.get_mut(s) = if *checked { on } else { off }.to_string()
        }
        (Bind::Steps(at, steps), Control::TrackBar(t)) => *at.get_mut(s) = steps.value(t.pos),
        (Bind::Quality(at), Control::TrackBar(t)) => {
            if let Some((v, _)) = REMOTE_QUALITIES.get(t.pos) {
                *at.get_mut(s) = v.to_string();
            }
        }
        (Bind::Scheme(at, own), Control::Combo(c)) => {
            if let Some(v) = c.items.get(c.selected) {
                let name = v.stands_for();
                *at.get_mut(s) = if name == *own { String::new() } else { name.into() };
            }
        }
        (Bind::GlassColor(at), Control::Combo(c)) => {
            let swatch = reprisekit::glass::SWATCHES.get(c.selected);
            let v = match swatch {
                Some(w) => w.name.to_string(),
                None => s.glass_custom.clone(),
            };
            if !v.is_empty() {
                if let Some(w) = swatch
                    && crate::model::glass_swatch(at.get(s)) != Some(w.name)
                {
                    s.glass_intensity = w.intensity.into();
                }
                *at.get_mut(s) = v;
            }
        }
        (Bind::Contrast(at), Control::Combo(c)) => {
            let picked = c.selected.checked_sub(1);
            match picked.and_then(|k| reprisekit::glass::contrast::Contrast::ALL.get(k)) {
                Some(k) => *at.get_mut(s) = k.name().into(),
                None if crate::appearancepage::contrast_row(at.get(s)) > 0 => at.get_mut(s).clear(),
                None => {}
            }
        }
        (Bind::Hex(at), Control::Color(b)) => {
            let own = at.get(s).is_empty()
                && b.color == crate::appearancepage::theme(s).colors.background;
            if !own {
                let c = b.color;
                *at.get_mut(s) = format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b);
            }
        }
        (Bind::Icon(at, name), Control::Check { checked, .. }) => {
            let icons = crate::model::system_icons_with(at.get(s), name, *checked);
            *at.get_mut(s) = icons;
        }
        (Bind::Member(at, name), Control::Check { checked, .. }) => {
            let list = at.get_mut(s);
            let has = list.iter().any(|n| n == name);
            if *checked && !has {
                list.push(name.to_string());
            } else if !*checked {
                list.retain(|n| n != name);
            }
        }
        (Bind::Quiet(at), Control::Check { checked, .. }) => {
            let shown = |id| match page.control(id) {
                Some(Control::Time(tf)) => Some(format!("{:02}:{:02}", tf.h, tf.m)),
                _ => None,
            };
            *at.get_mut(s) = if *checked {
                [QUIET_TIMES[1], QUIET_TIMES[3]].into_iter().filter_map(shown).collect()
            } else {
                Vec::new()
            };
        }
        (Bind::QuietTime(at, i), Control::Time(tf)) => {
            if let Some(t) = at.get_mut(s).get_mut(*i) {
                *t = format!("{:02}:{:02}", tf.h, tf.m);
            }
        }
        _ => {}
    }
}

/// An empty entry keeps its place; the ones at the end are dropped.
pub(crate) fn names(text: &str) -> Vec<String> {
    let mut list: Vec<String> = text.split(',').map(|s| s.trim().to_string()).collect();
    while list.last().is_some_and(String::is_empty) {
        list.pop();
    }
    list
}

/// Greyed while off where the copies can't run, so a ticked one can always be cleared.
pub(super) fn show_gpu_copy(
    page: &mut Form,
    on: bool,
    here: Result<(), reprisefs::gpucopy::Blocker>,
) {
    use reprisefs::gpucopy::{Blocker, MIN_KERNEL};
    page.set_enabled(SHM_GPU_COPY, on || here.is_ok());
    let why = match here {
        Ok(()) => String::new(),
        Err(Blocker::NotIntel) => tr!("pages-system-gpu-copy-needs-intel"),
        Err(Blocker::OldKernel) => {
            let version = format!("{}.{}", MIN_KERNEL.0, MIN_KERNEL.1);
            tr!("pages-system-gpu-copy-needs-linux", version = version)
        }
        Err(Blocker::NoDevice) => tr!("pages-system-gpu-copy-needs-udmabuf"),
    };
    page.set_text(SHM_GPU_COPY_WHY, &why);
}
