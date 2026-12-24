//! The binding between each control and its [`Settings`] field: writing, reading back and greying.

use super::appearance::{ANIM_CONTROLS, HOVER_CONTROLS, MOTION_CONTROLS, NL_CONTROLS, NL_TIMES};
use super::desktop::{
    DESKTOP_CONTROLS, DESKTOP_MOTION_NOTE, DRAG_SNAP_CONTROLS, DURATION_CONTROLS, FLIP_NOTE,
    FPS_CONTROLS, GLOW_CONTROLS, OVERVIEW_NOTE, REVEAL_CONTROLS, SEARCH_NOTE, SLIDE_MOTION_NOTE,
    TASKBAR_HEIGHT_CONTROLS, TASKBAR_HEIGHT_NOTE, flip_note, follow_bar_size, follow_contents,
    motion_note, overview_note, search_note, slide_motion_text,
};
use super::input::{
    BOUNCE_CONTROLS, MOUSE_KEYS_CONTROLS, SLOW_CONTROLS, STICKY_CONTROLS, TOUCHPAD_CONTROLS,
};
use super::system::{
    ALLOW_BOOST, BELL, CLIPBOARD_HISTORY, NOTIFICATION_SOUND, QUALITY_VALUE, REMOTE_BORDER,
    REMOTE_ENCODER, REMOTE_FRAME_RATE, REMOTE_LOCK_GRACE, REMOTE_LOCK_ON_LEAVE, REMOTE_PORT,
    REMOTE_QUALITY, REMOTE_SCREEN_LOCK, REMOTE_SCREEN_NOTE, REMOTE_SCREEN_SHOW, REMOTE_SECOND_JOIN,
    REMOTE_SECOND_REPLACE, REMOTE_SOUND, SESSION_EXCLUDE, SOUND_CONTROLS, SOUND_EVENTS,
    TERMINAL_APPS, clipboard_label, follow_lock, follow_screen, locker_note,
};
use super::{
    BOUNCE_DELAY, CURSOR_FIXED_ROWS, DEBUG_IN_CAPTURES, DEBUG_OVERLAY, DELAY_MAX, DELAY_MIN,
    DOUBLE_CLICK, GTK_FIXED_ROWS, KB_ADD, KB_CAPS, KB_COMPOSE, KB_DOWN, KB_LAYOUTS, KB_MODEL,
    KB_OPTIONS_NOTE, KB_REMOVE, KB_SWITCH_NOTE, KB_UP, KELVIN_MAX, KELVIN_MIN, KELVIN_STEP,
    MK_ACCEL, MK_SPEED, PRIVACY_LOCATION, SCROLL_SPEED, SHM_GPU_COPY, SHM_GPU_COPY_WHY,
    SPEED_STEPS, Steps, THUMBNAILERS, THUMBS, THUMBS_MB, THUMBS_SIZE, TRAY_CUSTOMIZE, WATER,
    WATER_STYLE, X11_NATIVE_SCALE, speed_text,
};
use crate::capturepage as cap;
use crate::notifypage::{AUTO_DND, QUIET, QUIET_DEFAULT, QUIET_TIMES};
use crate::registry::Page;
use reprisebus::locale::Keyboard;
use repriseconf::config::ShotScreen;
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
    AUDIO_CODECS, CAPS_LOCK, CLICK_METHODS, COMPOSE_KEY, CONTRASTS, CURSOR_SIZES, Choices,
    DESKTOPS_DEFAULT, ENCODERS, FONT_SMOOTHINGS, FRAME_RATES, GESTURE_FINGERS, HOT_CORNERS,
    INTERFACES, LOCK_GRACES, LOCK_MEDIA, Label, MENU_ANIMATIONS, PAGER_MARKS, PNG_COMPRESSIONS,
    POSITIONS, QT_PLATFORM_THEMES, RATE_MODES, RECORD_FRAME_RATES, REMOTE_ENCODERS,
    REMOTE_QUALITIES, SHOT_FORMATS, STARTMENU_POWERS, STARTMENU_STYLES, SUBPIXELS,
    SWITCH_ANIMATIONS, SWITCHER_SIZES, SWITCHER_STYLES, Settings, Shortcut, TASKBAR_BUTTONS,
    TASKBAR_POSITIONS, TEXT_SIZES, TITLE_DOUBLE_CLICKS, VIDEO_CODECS, VISUAL_BELLS, WATER_STYLES,
    XkbPick, and_list, keys_for, remote_quality_row,
};
use reprisekit::tr;

pub(super) enum Bind {
    Text(&'static str, Lens<Settings, String>),
    Num(&'static str, Lens<Settings, i64>),
    /// An up-down of minutes over a field in seconds, which shows a part of a minute as a whole
    /// one, so only 0 reads as off.
    Minutes(&'static str, Lens<Settings, i64>),
    /// A check box, or a two-row combo whose second row stands for true.
    Flag(&'static str, Lens<Settings, bool>),
    /// A combo whose picked row's value ([`combo::ListItem::stands_for`]) is the field's.
    Choice(&'static str, Lens<Settings, String>),
    Named(&'static str, Lens<Settings, String>, &'static Choices),
    /// A drop-down owning part of an xkb options field: its row's id replaces the others it owns.
    XkbOption(&'static str, Lens<Settings, String>, &'static XkbPick),
    /// A [`Bind::Choice`] whose first rows are the labels of `Choices` standing for their values (`cursor_default_row` for "").
    ChoiceOrDefault(&'static str, Lens<Settings, String>, &'static Choices),
    NamedNum(&'static str, Lens<Settings, i64>, &'static [(i64, Label)]),
    /// The "Use virtual desktops" check box: ticked is more than one desktop.
    /// Unticking writes 1; ticking writes the count the up-down beside it shows.
    UseDesktops(&'static str, Lens<Settings, i64>),
    /// The desktop water check box: ticked is any style, unticked "off"; ticking takes the style the combo shows.
    Water(&'static str, Lens<Settings, String>),
    WaterStyle(&'static str, Lens<Settings, String>),
    /// The desktop count's up-down, 2 up. One desktop shows the default count, so ticking the check box starts from it.
    Desktops(&'static str, Lens<Settings, i64>),
    Track(&'static str, Lens<Settings, i64>),
    Kelvin(&'static str, Lens<Settings, i64>),
    Radio(&'static str, Lens<Settings, String>, &'static str),
    /// A check box standing for the field holding its first value when ticked, its second when not.
    Switch(
        &'static str,
        Lens<Settings, String>,
        &'static str,
        &'static str,
    ),
    Time(&'static str, Lens<Settings, String>),
    Delay(&'static str, Lens<Settings, i64>),
    Steps(&'static str, Lens<Settings, i64>, Steps),
    /// The Remote Desktop quality trackbar: its positions stand for [`REMOTE_QUALITIES`], in order.
    Quality(&'static str, Lens<Settings, String>),
    /// A scheme combo: the interface's own row (`own`) stands for the empty string, any other row for its name.
    Scheme(&'static str, Lens<Settings, String>, &'static str),
    /// The glass colour combo: a swatch row for its name, the Custom row, last, for
    /// `Settings::glass_custom`, whose swatch it shows.
    GlassColor(&'static str, Lens<Settings, String>),
    /// The High Contrast combo under Glass: its first row (None) for any name but the four
    /// High Contrast schemes', which keeps that name, each other row for its scheme's name.
    Contrast(&'static str, Lens<Settings, String>),
    /// A trackbar whose position is the value less the first (glass intensity from 0, blur from 1).
    Level(&'static str, Lens<Settings, i64>, i64),
    /// A colour button against "#RRGGBB". Empty shows the desktop colour the look
    /// gives and stays empty while the button still shows it, so reading an untouched button back writes nothing.
    Hex(&'static str, Lens<Settings, String>),
    Icon(&'static str, Lens<Settings, Vec<String>>),
    /// An edit holding the list's entries apart by commas, an empty entry kept as one.
    Names(&'static str, Lens<Settings, Vec<String>>),
    /// As [`Bind::Names`] for app ids, an empty entry dropped.
    Ids(&'static str, Lens<Settings, Vec<String>>),
    /// A check box ticked while the list holds its name: a desktop widget.
    Member(&'static str, Lens<Settings, Vec<String>>, &'static str),
    /// The quiet hours check box: ticked while the list holds From and To. Unticking empties it;
    /// ticking takes the times the page's fields show.
    Quiet(&'static str, Lens<Settings, Vec<String>>),
    /// A quiet hours time field: entry `i`, or [`QUIET_DEFAULT`]'s while the list is off. A change
    /// writes entry `i` while the list is on.
    QuietTime(&'static str, Lens<Settings, Vec<String>>, usize),
}

pub(super) fn binds() -> Vec<Bind> {
    vec![
        Bind::Text("task_manager", lens!(task_manager)),
        Bind::Text("startmenu_banner", lens!(startmenu_banner)),
        Bind::Flag("desktop_icons", lens!(desktop_icons)),
        Bind::Flag(crate::backgroundpage::EXTENSIONS, lens!(hide_extensions)),
        Bind::Flag("start_icon", lens!(start_icon)),
        Bind::Flag("switcher_preview", lens!(switcher_preview)),
        Bind::Flag("switcher_desktop", lens!(switcher_desktop)),
        Bind::Flag("switcher_peek", lens!(switcher_peek)),
        Bind::Flag("switcher_flip", lens!(switcher_flip)),
        Bind::Flag("preview_taskbar", lens!(preview_taskbar)),
        Bind::Flag("osd_caps_lock", lens!(osd_caps_lock)),
        Bind::Flag("osd_num_lock", lens!(osd_num_lock)),
        Bind::Flag("osd_layout", lens!(osd_layout)),
        Bind::Flag(crate::displaypage::AUTO_ROTATE, lens!(auto_rotate)),
        Bind::Num("previews_fps", lens!(previews_fps)),
        Bind::Named("switcher_style", lens!(switcher_style), SWITCHER_STYLES),
        Bind::Named("switcher_size", lens!(switcher_size), SWITCHER_SIZES),
        Bind::Named(
            crate::defaultspage::DRIVE_INSERT,
            lens!(drive_insert),
            crate::model::DRIVE_INSERTS,
        ),
        Bind::Named(
            crate::defaultspage::SCRIPT_OPEN,
            lens!(script_open),
            crate::model::SCRIPT_OPENS,
        ),
        Bind::Flag(crate::defaultspage::CONFIRM_SCRIPTS, lens!(confirm_scripts)),
        Bind::Named(
            crate::defaultspage::SCRIPT_END,
            lens!(script_terminal),
            crate::model::SCRIPT_ENDS,
        ),
        Bind::Named("hot_corner", lens!(hot_corner), HOT_CORNERS),
        Bind::Flag(cap::SAVE, lens!(screenshot_save)),
        Bind::Num(cap::DELAY, lens!(screenshot_delay)),
        Bind::Switch(
            cap::SCREEN,
            lens!(screenshot_screen),
            ShotScreen::Pointer.name(),
            ShotScreen::All.name(),
        ),
        Bind::Named(cap::FORMAT, lens!(screenshot_format), SHOT_FORMATS),
        Bind::Named(
            cap::PNG_COMPRESSION,
            lens!(screenshot_png_compression),
            PNG_COMPRESSIONS,
        ),
        Bind::Level(cap::JPG_QUALITY, lens!(screenshot_jpg_quality), 1),
        Bind::Flag(cap::JXL_LOSSLESS, lens!(screenshot_jxl_lossless)),
        Bind::Level(cap::JXL_QUALITY, lens!(screenshot_jxl_quality), 1),
        Bind::Num(cap::JXL_EFFORT, lens!(screenshot_jxl_effort)),
        Bind::Named(cap::CODEC, lens!(recording_codec), VIDEO_CODECS),
        Bind::Named(cap::ENCODER, lens!(recording_encoder), ENCODERS),
        Bind::Named(cap::RATE, lens!(recording_rate), RATE_MODES),
        Bind::Level(cap::QUALITY, lens!(recording_quality), 1),
        Bind::Num(cap::BITRATE, lens!(recording_bitrate)),
        Bind::NamedNum(
            cap::FRAME_RATE,
            lens!(recording_frame_rate),
            RECORD_FRAME_RATES,
        ),
        Bind::Num(cap::KEYFRAME, lens!(recording_keyframe_interval)),
        Bind::Flag(cap::RECORD_SOUND, lens!(screenshot_record_sound)),
        Bind::Flag(cap::RECORD_MICROPHONE, lens!(screenshot_record_microphone)),
        Bind::Named(cap::AUDIO_CODEC, lens!(recording_audio_codec), AUDIO_CODECS),
        Bind::Num(cap::AUDIO_BITRATE, lens!(recording_audio_bitrate)),
        Bind::Flag(cap::AUDIO_VBR, lens!(recording_audio_vbr)),
        Bind::Num(cap::FLAC_COMPRESSION, lens!(recording_flac_compression)),
        Bind::Flag("clipboard_history", lens!(clipboard_history)),
        Bind::Ids(TERMINAL_APPS[1], lens!(clipboard_terminal_apps)),
        Bind::Named("interface", lens!(interface), INTERFACES),
        Bind::Scheme(
            crate::appearancepage::CLASSIC_SCHEME,
            lens!(color_scheme),
            crate::appearancepage::classic_default(),
        ),
        Bind::Scheme(
            crate::appearancepage::BLUE_SCHEME,
            lens!(color_scheme),
            reprisekit::blue::Variant::default().name(),
        ),
        Bind::GlassColor(crate::appearancepage::GLASS_COLOR, lens!(glass_color)),
        Bind::Contrast(crate::appearancepage::CONTRAST, lens!(color_scheme)),
        Bind::Named("mode", lens!(mode), crate::model::MODES),
        Bind::Scheme(
            crate::appearancepage::DARK_SCHEME,
            lens!(dark_color_scheme),
            repriseconf::config::CLASSIC_DARK_SCHEME,
        ),
        Bind::Time("dark_from", lens!(dark_from)),
        Bind::Time("dark_to", lens!(dark_to)),
        Bind::Named(
            "glass_material",
            lens!(glass_material),
            crate::model::GLASS_MATERIALS,
        ),
        Bind::Named(
            "glass_frame",
            lens!(glass_frame),
            crate::model::GLASS_FRAMES,
        ),
        Bind::Named(
            "glass_style",
            lens!(glass_style),
            crate::model::GLASS_STYLES,
        ),
        Bind::Named(
            "glass_notification_style",
            lens!(glass_notification_style),
            crate::model::GLASS_NOTIFY_STYLES,
        ),
        Bind::Level("glass_intensity", lens!(glass_intensity), 0),
        Bind::Flag("glass_transparency", lens!(glass_transparency)),
        Bind::Level("glass_blur", lens!(glass_blur), 1),
        Bind::Flag("glass_streaks", lens!(glass_streaks)),
        Bind::Flag("glass_fast_drag", lens!(glass_fast_drag)),
        Bind::Flag("glass_opaque_max", lens!(glass_opaque_max)),
        Bind::Flag("glass_blur_frames", lens!(glass_blur_frames)),
        Bind::Level("glass_orb_glow", lens!(glass_orb_glow), 0),
        Bind::Named("wallpaper_position", lens!(wallpaper_position), POSITIONS),
        Bind::NamedNum(
            crate::backgroundpage::INTERVAL,
            lens!(slideshow_interval),
            crate::model::SLIDE_INTERVALS,
        ),
        Bind::Flag("slideshow_shuffle", lens!(slideshow_shuffle)),
        Bind::Hex("background", lens!(background)),
        Bind::Icon("documents", lens!(system_icons)),
        Bind::Icon("computer", lens!(system_icons)),
        Bind::Icon("home", lens!(system_icons)),
        Bind::Member("widget_clock", lens!(desktop_widgets), "clock"),
        Bind::Member("widget_calendar", lens!(desktop_widgets), "calendar"),
        Bind::Member("widget_meter", lens!(desktop_widgets), "meter"),
        Bind::Member("sm_place_documents", lens!(startmenu_places), "documents"),
        Bind::Member("sm_place_pictures", lens!(startmenu_places), "pictures"),
        Bind::Member("sm_place_music", lens!(startmenu_places), "music"),
        Bind::Member("sm_place_computer", lens!(startmenu_places), "computer"),
        Bind::Member(
            "sm_place_control_panel",
            lens!(startmenu_places),
            "control-panel",
        ),
        Bind::Member("sm_place_printers", lens!(startmenu_places), "printers"),
        Bind::Member("sm_place_run", lens!(startmenu_places), "run"),
        Bind::Named(
            crate::menupage::POWER,
            lens!(startmenu_power),
            STARTMENU_POWERS,
        ),
        Bind::Num(crate::menupage::PROGRAMS, lens!(startmenu_programs)),
        Bind::UseDesktops("use_desktops", lens!(desktops)),
        Bind::Desktops("desktops", lens!(desktops)),
        Bind::Named(
            "desktop_animation",
            lens!(desktop_animation),
            SWITCH_ANIMATIONS,
        ),
        Bind::Num("desktop_animation_ms", lens!(desktop_animation_ms)),
        Bind::Named("pager_mark", lens!(pager_mark), PAGER_MARKS),
        Bind::Flag("wheel_on_desktop", lens!(wheel_on_desktop)),
        Bind::Names(super::desktop::DESKTOP_NAMES, lens!(desktop_names)),
        Bind::Flag("remember_windows", lens!(remember_windows)),
        Bind::Flag("window_tabs", lens!(window_tabs)),
        Bind::Flag("window_shake", lens!(window_shake)),
        Bind::Named(
            "title_double_click",
            lens!(title_double_click),
            TITLE_DOUBLE_CLICKS,
        ),
        Bind::Num("dim_inactive", lens!(dim_inactive)),
        Bind::Num("hidden_frame_rate", lens!(hidden_frame_rate)),
        Bind::Flag("session_restore", lens!(session_restore)),
        Bind::Ids(SESSION_EXCLUDE[1], lens!(session_exclude)),
        Bind::Flag("session_end_processes", lens!(session_end_processes)),
        Bind::Flag("restart_notice", lens!(restart_notice)),
        Bind::Named(
            "taskbar_position",
            lens!(taskbar_position),
            TASKBAR_POSITIONS,
        ),
        Bind::Named("taskbar_buttons", lens!(taskbar_buttons), TASKBAR_BUTTONS),
        Bind::Named("startmenu_style", lens!(startmenu_style), STARTMENU_STYLES),
        Bind::Flag("taskbar_pinned", lens!(taskbar_pinned)),
        Bind::Flag("taskbar_small_icons", lens!(taskbar_small_icons)),
        Bind::Flag("taskbar_show_desktop", lens!(taskbar_show_desktop)),
        Bind::Flag("taskbar_peek", lens!(taskbar_peek)),
        Bind::Flag("taskbar_tray_overflow", lens!(taskbar_tray_overflow)),
        Bind::Flag("taskbar_badges", lens!(taskbar_badges)),
        Bind::Flag("taskbar_per_monitor", lens!(taskbar_per_monitor)),
        Bind::Flag("taskbar_all_displays", lens!(taskbar_all_displays)),
        Bind::Flag("taskbar_network_meter", lens!(taskbar_network_meter)),
        Bind::Flag("taskbar_calendar_events", lens!(taskbar_calendar_events)),
        Bind::Flag(NOTIFICATION_SOUND, lens!(notification_sound)),
        Bind::Quiet(QUIET, lens!(quiet_hours)),
        Bind::QuietTime(QUIET_TIMES[1], lens!(quiet_hours), 0),
        Bind::QuietTime(QUIET_TIMES[3], lens!(quiet_hours), 1),
        Bind::Flag(AUTO_DND, lens!(auto_dnd)),
        Bind::Choice(SOUND_CONTROLS[1], lens!(sound_theme)),
        Bind::Flag(BELL, lens!(bell)),
        Bind::Flag(SOUND_EVENTS, lens!(sound_events)),
        Bind::Flag(ALLOW_BOOST, lens!(allow_boost)),
        Bind::Flag("taskbar_auto_hide", lens!(taskbar_auto_hide)),
        Bind::Flag("taskbar_reveal_on_edge", lens!(taskbar_reveal_on_edge)),
        Bind::Flag("taskbar_reveal_on_keys", lens!(taskbar_reveal_on_keys)),
        Bind::Flag(
            "taskbar_reveal_on_attention",
            lens!(taskbar_reveal_on_attention),
        ),
        Bind::Num("taskbar_attention_flash", lens!(taskbar_attention_flash)),
        Bind::Flag("recent_files", lens!(recent_files)),
        Bind::Flag(PRIVACY_LOCATION, lens!(location)),
        Bind::Flag("capture_border", lens!(capture_border)),
        Bind::Water(WATER, lens!(wallpaper_water)),
        Bind::WaterStyle(WATER_STYLE, lens!(wallpaper_water)),
        Bind::Flag(DEBUG_OVERLAY, lens!(debug_overlay)),
        Bind::Flag(DEBUG_IN_CAPTURES, lens!(debug_overlay_in_captures)),
        Bind::Flag(SHM_GPU_COPY, lens!(shm_gpu_copy)),
        Bind::Flag(X11_NATIVE_SCALE, lens!(xwayland_native_scale)),
        Bind::Flag("launcher_files", lens!(launcher_files)),
        Bind::Flag("launcher_contents", lens!(launcher_contents)),
        Bind::Flag("launcher_windows", lens!(launcher_windows)),
        Bind::Flag(THUMBS, lens!(thumbnail_cache)),
        Bind::Num(THUMBS_MB, lens!(thumbnail_max_mb)),
        Bind::Flag(THUMBNAILERS, lens!(external_thumbnailers)),
        Bind::Text("font_family", lens!(font_family)),
        Bind::Num("font_size_px", lens!(font_size_px)),
        Bind::Flag("font_antialias", lens!(font_antialias)),
        Bind::Named("font_subpixel", lens!(font_subpixel), SUBPIXELS),
        Bind::Named("font_contrast", lens!(font_contrast), CONTRASTS),
        Bind::Text("font_shell_dlg", lens!(font_shell_dlg)),
        Bind::Choice("icon_theme", lens!(icon_theme)),
        Bind::ChoiceOrDefault("cursor_theme", lens!(cursor_theme), CURSOR_FIXED_ROWS),
        Bind::ChoiceOrDefault("gtk_theme", lens!(gtk_theme), GTK_FIXED_ROWS),
        Bind::Named(
            "qt_platform_theme",
            lens!(qt_platform_theme),
            QT_PLATFORM_THEMES,
        ),
        Bind::Named("font_smoothing", lens!(font_smoothing), FONT_SMOOTHINGS),
        Bind::Flag("gtk4_colors", lens!(gtk4_colors)),
        Bind::NamedNum("cursor_size", lens!(cursor_size), CURSOR_SIZES),
        Bind::Num("frame_width", lens!(frame_width)),
        Bind::Num("caption_height", lens!(caption_height)),
        Bind::Num("taskbar_height", lens!(taskbar_height)),
        Bind::Num("taskbar_side_width", lens!(taskbar_side_width)),
        Bind::Num("menu_shadow", lens!(menu_shadow)),
        Bind::Num("menu_hover_ms", lens!(menu_hover_ms)),
        Bind::Num("menu_fade_ms", lens!(menu_fade_ms)),
        Bind::Named("menu_animation", lens!(menu_animation), MENU_ANIMATIONS),
        Bind::Flag("window_animation", lens!(window_animation)),
        Bind::Num("window_open_ms", lens!(window_open_ms)),
        Bind::Num("window_close_ms", lens!(window_close_ms)),
        Bind::Flag("hover_fade", lens!(hover_fade)),
        Bind::Num("hover_in_ms", lens!(hover_in_ms)),
        Bind::Num("hover_out_ms", lens!(hover_out_ms)),
        Bind::Flag("taskbar_slide", lens!(taskbar_slide)),
        Bind::Flag("session_fade", lens!(session_fade)),
        Bind::Flag("logon_animation", lens!(logon_animation)),
        Bind::Flag("peek_fade", lens!(peek_fade)),
        Bind::Flag("tooltip_fade", lens!(tooltip_fade)),
        Bind::Flag("preview_fade", lens!(preview_fade)),
        Bind::Flag("switcher_fade", lens!(switcher_fade)),
        Bind::Flag("switcher_glide", lens!(switcher_glide)),
        Bind::Flag("minimize_animation", lens!(minimize_animation)),
        Bind::Flag("task_button_slide", lens!(task_button_slide)),
        Bind::Flag("reduce_motion", lens!(reduce_motion)),
        Bind::Flag(crate::magnifierpage::REDUCE_MOTION, lens!(reduce_motion)),
        Bind::Steps("double_click_ms", lens!(double_click_ms), DOUBLE_CLICK),
        Bind::Choice(KB_MODEL, lens!(kb_model)),
        Bind::Text("kb_options", lens!(kb_options)),
        Bind::XkbOption(KB_COMPOSE, lens!(kb_options), &COMPOSE_KEY),
        Bind::XkbOption(KB_CAPS, lens!(kb_options), &CAPS_LOCK),
        Bind::Num("repeat_rate", lens!(repeat_rate)),
        Bind::Num("repeat_delay", lens!(repeat_delay)),
        Bind::Flag("shortcut_overlay", lens!(shortcut_overlay)),
        Bind::Num("shortcut_overlay_ms", lens!(shortcut_overlay_ms)),
        Bind::Flag("layout_per_window", lens!(layout_per_window)),
        Bind::Text("standby", lens!(standby)),
        Bind::Text("poweroff", lens!(poweroff)),
        Bind::Text("reboot", lens!(reboot)),
        Bind::Text("hibernate", lens!(hibernate)),
        Bind::Flag("lock_on_sleep", lens!(lock_on_sleep)),
        Bind::Minutes("lock_after", lens!(lock_after)),
        Bind::Num("lock_fade", lens!(lock_fade)),
        Bind::Num(crate::saverpage::AWAY_AFTER, lens!(away_after_s)),
        Bind::Named(
            crate::saverpage::LOCK_MEDIA_ID,
            lens!(lock_media),
            LOCK_MEDIA,
        ),
        Bind::Num("low_space_percent", lens!(low_space_percent)),
        Bind::Num(REMOTE_PORT, lens!(remote_port)),
        Bind::Quality(REMOTE_QUALITY, lens!(remote_quality)),
        Bind::NamedNum(REMOTE_FRAME_RATE, lens!(remote_frame_rate), FRAME_RATES),
        Bind::Named(REMOTE_ENCODER, lens!(remote_encoder), REMOTE_ENCODERS),
        Bind::Flag(REMOTE_SOUND, lens!(remote_sound)),
        Bind::Flag(REMOTE_LOCK_ON_LEAVE, lens!(remote_lock_on_leave)),
        Bind::NamedNum(REMOTE_LOCK_GRACE, lens!(remote_lock_grace_s), LOCK_GRACES),
        Bind::Flag(REMOTE_BORDER, lens!(remote_capture_border)),
        Bind::Radio(REMOTE_SCREEN_SHOW, lens!(remote_laptop_screen), "show"),
        Bind::Radio(REMOTE_SCREEN_LOCK, lens!(remote_laptop_screen), "lock"),
        Bind::Radio(REMOTE_SECOND_JOIN, lens!(remote_second_client), "join"),
        Bind::Radio(
            REMOTE_SECOND_REPLACE,
            lens!(remote_second_client),
            "replace",
        ),
        Bind::Track("mouse_speed", lens!(mouse_speed)),
        Bind::Flag("mouse_accel", lens!(mouse_accel)),
        Bind::Flag("mouse_natural", lens!(mouse_natural)),
        Bind::Flag("mouse_middle", lens!(mouse_middle)),
        Bind::Flag("mouse_left_handed", lens!(mouse_left_handed)),
        Bind::Steps(
            "mouse_scroll_speed",
            lens!(mouse_scroll_speed),
            SCROLL_SPEED,
        ),
        Bind::Track("touchpad_speed", lens!(touchpad_speed)),
        Bind::Flag("touchpad_accel", lens!(touchpad_accel)),
        Bind::Flag("touchpad_natural", lens!(touchpad_natural)),
        Bind::Flag("touchpad_left_handed", lens!(touchpad_left_handed)),
        Bind::Steps(
            "touchpad_scroll_speed",
            lens!(touchpad_scroll_speed),
            SCROLL_SPEED,
        ),
        Bind::Flag("touchpad_enabled", lens!(touchpad_enabled)),
        Bind::Flag("disable_with_mouse", lens!(disable_with_mouse)),
        Bind::Named("click_method", lens!(click_method), CLICK_METHODS),
        Bind::Flag("tap_to_click", lens!(tap_to_click)),
        Bind::Flag("two_finger_scroll", lens!(two_finger_scroll)),
        Bind::Flag(
            "two_finger_tap_right_click",
            lens!(two_finger_tap_right_click),
        ),
        Bind::Flag("disable_while_typing", lens!(disable_while_typing)),
        Bind::Flag("gestures_enabled", lens!(gestures_enabled)),
        Bind::NamedNum("gesture_fingers", lens!(gesture_fingers), GESTURE_FINGERS),
        Bind::Flag("snap_enabled", lens!(snap_enabled)),
        Bind::Flag("snap_picker", lens!(snap_picker)),
        Bind::Flag("snap_bar", lens!(snap_bar)),
        Bind::Text("snap_layouts", lens!(snap_layouts)),
        Bind::Num("snap_distance", lens!(snap_distance)),
        Bind::Flag("nl_enabled", lens!(nl_enabled)),
        Bind::Kelvin("nl_temperature", lens!(nl_temperature)),
        Bind::Radio("nl_sun", lens!(nl_schedule), "sun"),
        Bind::Radio("nl_fixed", lens!(nl_schedule), "fixed"),
        Bind::Time("nl_from", lens!(nl_from)),
        Bind::Time("nl_to", lens!(nl_to)),
        Bind::Flag("sticky_keys", lens!(sticky_keys)),
        Bind::Flag("sticky_lock", lens!(sticky_lock)),
        Bind::Flag("sticky_two_keys_off", lens!(sticky_two_keys_off)),
        Bind::Flag("slow_keys", lens!(slow_keys)),
        Bind::Delay("slow_keys_delay", lens!(slow_keys_delay)),
        Bind::Flag("bounce_keys", lens!(bounce_keys)),
        Bind::Steps("bounce_keys_delay", lens!(bounce_keys_delay), BOUNCE_DELAY),
        Bind::Flag("key_shortcuts", lens!(key_shortcuts)),
        Bind::Flag("high_contrast_shortcut", lens!(high_contrast_shortcut)),
        Bind::Named(
            "color_filter",
            lens!(color_filter),
            crate::magnifierpage::FILTERS,
        ),
        Bind::Level("color_filter_intensity", lens!(color_filter_intensity), 0),
        Bind::Switch(
            "magnifier_follow",
            lens!(magnifier_follow),
            "pointer+focus",
            "pointer",
        ),
        Bind::Flag("mouse_keys", lens!(mouse_keys)),
        Bind::Flag("mouse_keys_num_lock", lens!(mouse_keys_num_lock)),
        Bind::Steps("mouse_keys_speed", lens!(mouse_keys_speed), MK_SPEED),
        Bind::Steps(
            "mouse_keys_acceleration",
            lens!(mouse_keys_acceleration),
            MK_ACCEL,
        ),
        Bind::NamedNum("text_size", lens!(text_size), TEXT_SIZES),
        Bind::Named("visual_bell", lens!(visual_bell), VISUAL_BELLS),
        Bind::Flag("locate_pointer", lens!(locate_pointer)),
    ]
}

fn hhmm(s: &str) -> (u32, u32) {
    s.split_once(':')
        .and_then(|(h, m)| Some((h.trim().parse().ok()?, m.trim().parse().ok()?)))
        .filter(|&(h, m)| h < 24 && m < 60)
        .unwrap_or((0, 0))
}

/// A speed in tenths as the percent beside its trackbar.
fn percent(tenths: i64) -> String {
    tr!("pages-bind-percent", n = (tenths * 10).to_string())
}

/// Select the row of `pick` that `options` holds; an id of its family it lacks shows as itself after its rows.
fn show_xkb_option(c: &mut combo::Combo, pick: &XkbPick, options: &str) {
    let want = pick.get(options);
    c.select_or_add(pick.rows.iter().position(|(v, _)| *v == want), want);
}

fn kelvin_pos(k: i64) -> usize {
    ((k.clamp(KELVIN_MIN, KELVIN_MAX) - KELVIN_MIN + KELVIN_STEP / 2) / KELVIN_STEP) as usize
}

impl Bind {
    pub(super) fn id(&self) -> &'static str {
        match self {
            Bind::Text(id, _)
            | Bind::Num(id, _)
            | Bind::Minutes(id, _)
            | Bind::Flag(id, _)
            | Bind::Choice(id, _)
            | Bind::Named(id, _, _)
            | Bind::XkbOption(id, _, _)
            | Bind::ChoiceOrDefault(id, ..)
            | Bind::NamedNum(id, _, _)
            | Bind::UseDesktops(id, _)
            | Bind::Water(id, _)
            | Bind::WaterStyle(id, _)
            | Bind::Desktops(id, _)
            | Bind::Track(id, _)
            | Bind::Kelvin(id, _)
            | Bind::Radio(id, _, _)
            | Bind::Switch(id, _, _, _)
            | Bind::Time(id, _)
            | Bind::Delay(id, _)
            | Bind::Steps(id, _, _)
            | Bind::Quality(id, _)
            | Bind::Scheme(id, _, _)
            | Bind::GlassColor(id, _)
            | Bind::Contrast(id, _)
            | Bind::Level(id, _, _)
            | Bind::Hex(id, _)
            | Bind::Icon(id, _)
            | Bind::Names(id, _)
            | Bind::Ids(id, _)
            | Bind::Member(id, _, _)
            | Bind::Quiet(id, _)
            | Bind::QuietTime(id, _, _) => id,
        }
    }

    /// `text` as a [`Bind::Names`] or [`Bind::Ids`] list.
    fn list(&self, text: &str) -> Vec<String> {
        let mut list = names(text);
        if matches!(self, Bind::Ids(..)) {
            list.retain(|n| !n.is_empty());
        }
        list
    }

    /// Move the field this control writes off its value in `s`.
    fn nudge(&self, s: &mut Settings) {
        match self {
            Bind::Text(_, at)
            | Bind::Choice(_, at)
            | Bind::Named(_, at, _)
            | Bind::XkbOption(_, at, _)
            | Bind::ChoiceOrDefault(_, at, _)
            | Bind::Water(_, at)
            | Bind::WaterStyle(_, at)
            | Bind::Radio(_, at, _)
            | Bind::Switch(_, at, _, _)
            | Bind::Time(_, at)
            | Bind::Quality(_, at)
            | Bind::Scheme(_, at, _)
            | Bind::GlassColor(_, at)
            | Bind::Contrast(_, at)
            | Bind::Hex(_, at) => at.get_mut(s).push('\u{1}'),
            Bind::Num(_, at)
            | Bind::Minutes(_, at)
            | Bind::NamedNum(_, at, _)
            | Bind::UseDesktops(_, at)
            | Bind::Desktops(_, at)
            | Bind::Track(_, at)
            | Bind::Kelvin(_, at)
            | Bind::Delay(_, at)
            | Bind::Steps(_, at, _)
            | Bind::Level(_, at, _) => *at.get_mut(s) += 1,
            Bind::Flag(_, at) => *at.get_mut(s) ^= true,
            Bind::Icon(_, at) => at.get_mut(s).push(String::new()),
            Bind::Names(_, at)
            | Bind::Ids(_, at)
            | Bind::Quiet(_, at)
            | Bind::QuietTime(_, at, _) => at.get_mut(s).push("\u{1}".into()),
            Bind::Member(_, at, name) => {
                let list = at.get_mut(s);
                match list.iter().position(|n| n == name) {
                    Some(i) => drop(list.remove(i)),
                    None => list.push(name.to_string()),
                }
            }
        }
    }
}

type Nudge = fn(&mut Settings);

/// The controls that write their keys outside [`binds`]: lists, pickers and the dialogs a page
/// opens, each with what it moves.
fn unbound() -> [(&'static str, Nudge); 13] {
    [
        // The rows the format, rate mode and audio codec swap: Restore Defaults takes every one.
        (cap::STATUS, |s| {
            s.screenshot_png_compression.push('\u{1}');
            s.screenshot_jpg_quality += 1;
            s.screenshot_jxl_lossless = !Settings::default().screenshot_jxl_lossless;
            s.screenshot_jxl_quality += 1;
            s.screenshot_jxl_effort += 1;
            s.recording_quality += 1;
            s.recording_bitrate += 1;
            s.recording_audio_bitrate += 1;
            s.recording_audio_vbr = !Settings::default().recording_audio_vbr;
            s.recording_flac_compression += 1;
        }),
        (KB_LAYOUTS, |s| {
            s.kb_layout.push('\u{1}');
            s.kb_variant.push('\u{1}');
        }),
        (crate::backgroundpage::WALLPAPER, |s| {
            s.wallpaper.push('\u{1}');
            s.slideshow.push('\u{1}');
            s.wallpaper_desktops.push("\u{1}".into());
        }),
        (crate::saverpage::SAVER, |s| {
            s.saver.push('\u{1}');
            s.saver_folder.push('\u{1}');
            s.saver_cycle ^= true;
            for n in [
                &mut s.saver_speed,
                &mut s.saver_stars,
                &mut s.saver_shapes,
                &mut s.saver_photo_seconds,
            ] {
                *n += 1;
            }
        }),
        (crate::saverpage::WAIT, |s| s.blank_after += 1),
        // The box holds the bar's height or its width: Restore Defaults takes both.
        (TASKBAR_HEIGHT_NOTE, |s| {
            s.taskbar_height += 1;
            s.taskbar_side_width += 1;
        }),
        (crate::saverpage::AWAY, |s| s.away_device.push('\u{1}')),
        (crate::defaultspage::TERMINAL, |s| s.terminal.push('\u{1}')),
        (crate::defaultspage::TERMINAL_ARGS, |s| {
            s.terminal.push('\u{1}')
        }),
        (crate::notifypage::PROGRAMS, |s| {
            s.notify_no_balloons.push("\u{1}".into());
            s.notify_no_sounds.push("\u{1}".into());
        }),
        (crate::clipaccess::LIST, |s| {
            s.clipboard_trusted.push("\u{1}".into())
        }),
        (super::PASSWORD_PROMPTS, |s| {
            s.focus_prompts.push("\u{1}".into())
        }),
        (crate::providerpage::LIST, |s| {
            s.launcher_providers.push("\u{1}".into());
            s.launcher_providers_off.push("\u{1}".into());
        }),
    ]
}

/// The config keys `form`'s controls write, in the field table's order: each control's field
/// nudged off the defaults and the keys that moved read back from the field table. Worked out
/// once per set of control ids.
pub fn keys_of(form: &Form) -> Vec<Key> {
    type Memo = std::collections::HashMap<Vec<&'static str>, Vec<Key>>;
    thread_local! {
        static MEMO: std::cell::RefCell<Memo> = Default::default();
    }
    let ids: Vec<&'static str> = form.items.iter().map(|i| i.id).collect();
    MEMO.with_borrow_mut(|memo| memo.entry(ids).or_insert_with(|| nudged_keys(form)).clone())
}

/// The labels page `p` shows on the controls that write `keys`, each once, in `keys`' order. A
/// key no labelled control on `p` writes reads `table.name`.
pub fn key_labels(p: Page, keys: &[Key]) -> Vec<String> {
    let base = crate::model::defaults("", "");
    let moved = |nudge: &dyn Fn(&mut Settings)| {
        let mut s = base.clone();
        nudge(&mut s);
        crate::model::keys_apart(base, &s)
    };
    let binds = binds();
    let writers: Vec<(&'static str, Vec<Key>)> = (binds.iter())
        .filter(|b| p.control_label(b.id()).is_some())
        .map(|b| (b.id(), moved(&|s| b.nudge(s))))
        .chain(
            (unbound().into_iter())
                .filter(|(id, _)| p.control_label(id).is_some())
                .map(|(id, nudge)| (id, moved(&nudge))),
        )
        .chain([(
            crate::menupage::TREE,
            vec![crate::startmenu::STARTMENU, crate::startmenu::CHANGES],
        )])
        .collect();
    let mut out: Vec<String> = Vec::new();
    for k in keys {
        let mut named = (writers.iter())
            .filter(|(_, written)| written.contains(k))
            .filter_map(|(id, _)| p.control_label(id))
            .map(str::to_string)
            .peekable();
        let names: Vec<String> = match named.peek() {
            Some(_) => named.collect(),
            None if *k == crate::model::KEYBINDS => vec![tr!("pages-input-shortcuts")],
            None => vec![match k.table {
                "" => k.name.to_string(),
                t => format!("{t}.{}", k.name),
            }],
        };
        for n in names {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

fn nudged_keys(form: &Form) -> Vec<Key> {
    let base = crate::model::defaults("", "");
    let mut moved = base.clone();
    for b in binds().iter().filter(|b| form.item(b.id()).is_some()) {
        b.nudge(&mut moved);
    }
    for (id, nudge) in unbound() {
        if form.item(id).is_some() {
            nudge(&mut moved);
        }
    }
    crate::model::keys_apart(base, &moved)
}

/// Push `s` into every bound control and the Layouts list. An edit whose text already holds its
/// value keeps its caret; the rest are rebuilt, so never call it on a keystroke.
pub fn write(sheet: &mut PropSheet, s: &Settings, reg: &[Layout], system: &[(String, String)]) {
    fill_layouts(sheet, s, reg, system, None);
    crate::menupage::fill(&mut sheet.pages[Page::StartMenu.index()], &s.startmenu);
    crate::rulespage::fill(
        &mut sheet.pages[Page::WindowRules.index()],
        &s.window_rules,
        None,
    );
    write_forms(sheet, s);
    follow(sheet, s);
}

pub fn write_forms(sheet: &mut PropSheet, s: &Settings) {
    for page in &mut sheet.pages {
        write_form(page, s);
    }
}

/// Push `s` into the bound controls `form` has; [`write`] says which edits are rebuilt.
pub fn write_form(form: &mut Form, s: &Settings) {
    for b in binds() {
        let Some(item) = form.item_mut(b.id()) else {
            continue;
        };
        match (&b, &mut item.control) {
            (Bind::Text(_, at), Control::Edit { edit, first, .. }) if edit.text() != *at.get(s) => {
                *edit = TextEdit::new(at.get(s).clone(), false);
                first.set(0);
            }
            (Bind::Names(_, at) | Bind::Ids(_, at), Control::Edit { edit, first, .. })
                if b.list(edit.text()) != *at.get(s) =>
            {
                *edit = TextEdit::new(at.get(s).join(", "), false);
                first.set(0);
            }
            (Bind::Num(_, at), Control::UpDown(u)) => {
                u.set(*at.get(s) as i32);
            }
            (Bind::Minutes(_, at), Control::UpDown(u)) => {
                let (minutes, over) = (*at.get(s) / 60, *at.get(s) % 60);
                u.set((minutes + i64::from(over > 0)).min(i32::MAX.into()) as i32);
            }
            (Bind::Flag(_, at), Control::Check { checked, .. }) => *checked = *at.get(s),
            (Bind::Flag(_, at), Control::Combo(c)) => c.selected = usize::from(*at.get(s)),
            (Bind::Choice(_, at), Control::Combo(c)) if c.enabled => {
                // A value the list does not offer (a theme that went away) joins it rather than being dropped.
                // A greyed list keeps the row its page picked (no theme installed).
                c.select_value(at.get(s));
            }
            (Bind::ChoiceOrDefault(_, at, fixed), Control::Combo(c)) => {
                let v = at.get(s).as_str();
                let want = fixed
                    .iter()
                    .find(|(f, _)| *f == v)
                    .map_or_else(|| v.to_string(), |(_, row)| row());
                c.select_text(&want);
            }
            (Bind::NamedNum(_, at, choices), Control::Combo(c)) => {
                let want = *at.get(s);
                let i = choices.iter().position(|(v, _)| *v == want);
                c.select_or_add(i, &want.to_string());
            }
            (Bind::Named(_, at, choices), Control::Combo(c)) => {
                let want = at.get(s);
                // A value the config does not know shows as itself after the known ones.
                c.select_or_add(choices.iter().position(|(v, _)| v == want), want);
            }
            (Bind::XkbOption(_, at, pick), Control::Combo(c)) => {
                show_xkb_option(c, pick, at.get(s))
            }
            (Bind::UseDesktops(_, at), Control::Check { checked, .. }) => *checked = *at.get(s) > 1,
            (Bind::Water(_, at), Control::Check { checked, .. }) => *checked = at.get(s) != "off",
            (Bind::WaterStyle(_, at), Control::Combo(c)) => {
                if let Some(i) = WATER_STYLES.iter().position(|(v, _)| v == at.get(s)) {
                    c.selected = i;
                }
            }
            (Bind::Desktops(_, at), Control::UpDown(u)) => {
                let n = match *at.get(s) {
                    n if n > 1 => n,
                    _ => DESKTOPS_DEFAULT,
                };
                u.set(n as i32);
            }
            (Bind::Track(_, at), Control::TrackBar(t)) => {
                t.set((*at.get(s) + 10).clamp(0, SPEED_STEPS as i64 - 1) as usize);
            }
            (Bind::Kelvin(_, at), Control::TrackBar(t)) => {
                t.set(kelvin_pos(*at.get(s)));
            }
            (Bind::Radio(_, at, value), Control::Radio { checked, .. }) => {
                *checked = at.get(s) == value;
            }
            (Bind::Switch(_, at, on, _), Control::Check { checked, .. }) => {
                *checked = at.get(s) == on;
            }
            (Bind::Time(_, at), Control::Time(tf)) => {
                let (h, m) = hhmm(at.get(s));
                tf.set(h, m, 0);
            }
            (Bind::Delay(_, at), Control::TrackBar(t)) => {
                t.set((at.get(s).clamp(&DELAY_MIN, &DELAY_MAX) - DELAY_MIN) as usize);
            }
            (Bind::Steps(_, at, steps), Control::TrackBar(t)) => {
                t.set(steps.pos(*at.get(s)));
            }
            (Bind::Quality(_, at), Control::TrackBar(t)) => {
                t.set(remote_quality_row(at.get(s)));
            }
            (Bind::Scheme(_, at, own), Control::Combo(c)) => {
                let want = match at.get(s).as_str() {
                    "" => *own,
                    v => v,
                };
                // A name the list lacks (another interface's) shows as itself.
                c.select_text(want);
            }
            (Bind::GlassColor(_, at), Control::Combo(c)) => {
                if let Some(custom) = c.items.last_mut() {
                    custom.swatch = Color::parse(&s.glass_custom);
                }
                c.selected = crate::appearancepage::glass_row(at.get(s), c.items.len());
            }
            (Bind::Contrast(_, at), Control::Combo(c)) => {
                c.selected = crate::appearancepage::contrast_row(at.get(s));
            }
            (Bind::Level(_, at, first), Control::TrackBar(t)) => {
                t.set((*at.get(s) - first).clamp(0, 100) as usize);
            }
            (Bind::Hex(_, at), Control::Color(b)) => {
                b.color = Color::parse(at.get(s))
                    .unwrap_or_else(|| crate::appearancepage::theme(s).colors.background);
            }
            (Bind::Icon(name, at) | Bind::Member(_, at, name), Control::Check { checked, .. }) => {
                *checked = at.get(s).iter().any(|n| n == name);
            }
            (Bind::Quiet(_, at), Control::Check { checked, .. }) => *checked = at.get(s).len() == 2,
            (Bind::QuietTime(_, at, i), Control::Time(tf)) => {
                let (h, m) = match &at.get(s)[..] {
                    [from, to] => hhmm([from, to][*i]),
                    _ => hhmm(QUIET_DEFAULT[*i]),
                };
                tf.set(h, m, 0);
            }
            _ => {}
        }
    }
}

/// Grey and refill the controls that follow another's value; runs from `write` and every read-back.
pub fn follow(sheet: &mut PropSheet, s: &Settings) {
    crate::appearancepage::follow(sheet, s);
    crate::backgroundpage::follow(&mut sheet.pages[Page::Background.index()], s);
    crate::saverpage::follow(&mut sheet.pages[Page::ScreenSaverLock.index()], s);
    cap::follow(sheet, s);
    let thumbnails = s.switcher_style == "thumbnails";
    let live = s.preview_taskbar || thumbnails || s.switcher_preview;
    let many = s.desktops > 1;
    let sp = &mut sheet.pages[Page::Switcher.index()];
    sp.set_enabled("switcher_preview", !thumbnails);
    sp.set_enabled("switcher_size_label", thumbnails);
    sp.set_enabled("switcher_size", thumbnails);
    sp.set_enabled("switcher_flip", s.interface == "glass");
    let wp = &mut sheet.pages[Page::WindowBehavior.index()];
    for id in DRAG_SNAP_CONTROLS {
        wp.set_enabled(id, s.snap_enabled);
    }
    follow_bar_size(&mut sheet.pages[Page::Taskbar.index()], s);
    let dp = &mut sheet.pages[Page::VirtualDesktops.index()];
    for id in DESKTOP_CONTROLS {
        dp.set_enabled(id, many);
    }
    for id in ["pager_mark_label", "pager_mark"] {
        dp.set_enabled(id, many && s.interface == "glass");
    }
    let moving = !s.reduce_motion;
    for id in ["animation_label", "desktop_animation"] {
        dp.set_enabled(id, many && moving);
    }
    for id in DURATION_CONTROLS {
        dp.set_enabled(id, many && moving && s.desktop_animation != "none");
    }
    dp.set_text(
        DESKTOP_MOTION_NOTE,
        &if moving { String::new() } else { motion_note() },
    );
    let fonts = &mut sheet.pages[Page::FontsAndIcons.index()];
    for id in [
        "subpixel_label",
        "font_subpixel",
        "contrast_label",
        "font_contrast",
    ] {
        fonts.set_enabled(id, s.font_antialias);
    }
    let nl = &mut sheet.pages[Page::NightLight.index()];
    for id in NL_CONTROLS {
        nl.set_enabled(id, s.nl_enabled);
    }
    for id in NL_TIMES {
        nl.set_enabled(id, s.nl_enabled && s.nl_schedule == "fixed");
    }
    nl.set_text(
        "nl_temp_value",
        &tr!("pages-bind-kelvin", n = s.nl_temperature.to_string()),
    );
    let kb = &mut sheet.pages[Page::Keyboard.index()];
    for (id, pick) in [(KB_COMPOSE, &COMPOSE_KEY), (KB_CAPS, &CAPS_LOCK)] {
        if let Some(Control::Combo(c)) = kb.item_mut(id).map(|i| &mut i.control) {
            show_xkb_option(c, pick, &s.kb_options);
        }
    }
    let note = options_note(kb, s);
    kb.set_lines(KB_OPTIONS_NOTE, &[note]);
    // A drop-down's pick rewrites the options the edit shows; typing there leaves them equal.
    if let Some(Control::Edit { edit, first, .. }) =
        kb.item_mut("kb_options").map(|i| &mut i.control)
        && edit.text() != s.kb_options
    {
        *edit = TextEdit::new(s.kb_options.clone(), false);
        first.set(0);
    }
    let mouse = &mut sheet.pages[Page::Mouse.index()];
    mouse.set_text(
        "double_click_value",
        &tr!("pages-bind-ms", n = s.double_click_ms.to_string()),
    );
    mouse.set_text("mouse_scroll_value", &percent(s.mouse_scroll_speed));
    mouse.set_text("mouse_speed_value", &speed_text(s.mouse_speed));
    let pad = &mut sheet.pages[Page::Touchpad.index()];
    for id in TOUCHPAD_CONTROLS {
        pad.set_enabled(id, s.touchpad_enabled);
    }
    pad.set_enabled(
        "two_finger_tap_right_click",
        s.touchpad_enabled && s.tap_to_click,
    );
    pad.set_enabled("gesture_fingers", s.touchpad_enabled && s.gestures_enabled);
    pad.set_text("touchpad_scroll_value", &percent(s.touchpad_scroll_speed));
    pad.set_text("touchpad_speed_value", &speed_text(s.touchpad_speed));
    let ax = &mut sheet.pages[Page::TextKeys.index()];
    for id in STICKY_CONTROLS {
        ax.set_enabled(id, s.sticky_keys);
    }
    for id in SLOW_CONTROLS {
        ax.set_enabled(id, s.slow_keys);
    }
    for id in BOUNCE_CONTROLS {
        ax.set_enabled(id, s.bounce_keys);
    }
    let seconds = |tenths: i64| tr!("pages-bind-seconds", n = tenths as f64 / 10.0);
    ax.set_text("slow_delay_value", &seconds(s.slow_keys_delay));
    ax.set_text("bounce_delay_value", &seconds(s.bounce_keys_delay));
    let pointer = &mut sheet.pages[Page::PointerAlerts.index()];
    for id in MOUSE_KEYS_CONTROLS {
        pointer.set_enabled(id, s.mouse_keys);
    }
    let vision = &mut sheet.pages[Page::MagnifierFilters.index()];
    crate::magnifierpage::follow(vision, s);
    vision.set_check(crate::magnifierpage::REDUCE_MOTION, s.reduce_motion);
    let fx = &mut sheet.pages[Page::Effects.index()];
    fx.set_check("reduce_motion", s.reduce_motion);
    for id in MOTION_CONTROLS {
        fx.set_enabled(id, moving);
    }
    fx.set_enabled("menu_animation", moving);
    for id in ANIM_CONTROLS {
        fx.set_enabled(id, moving && s.window_animation);
    }
    for id in HOVER_CONTROLS {
        fx.set_enabled(id, moving && s.hover_fade);
    }
    let np = &mut sheet.pages[Page::Notifications.index()];
    for id in QUIET_TIMES {
        np.set_enabled(id, s.quiet_hours.len() == 2);
    }
    for id in ["notify_style_label", "glass_notification_style"] {
        np.set_enabled(id, s.interface == "glass");
    }
    let note = match s.interface == "glass" {
        true => String::new(),
        false => tr!("pages-system-only-glass-draws-balloons-in-a"),
    };
    np.set_text(crate::notifypage::STYLE_NOTE, &note);
    follow_contents(&mut sheet.pages[Page::Search.index()], s.launcher_files);
    let tb = &mut sheet.pages[Page::Taskbar.index()];
    for id in REVEAL_CONTROLS {
        tb.set_enabled(id, s.taskbar_auto_hide);
    }
    tb.set_enabled(TRAY_CUSTOMIZE, s.taskbar_tray_overflow);
    tb.set_enabled("taskbar_per_monitor", s.taskbar_all_displays);
    tb.set_enabled("taskbar_slide", moving);
    tb.set_text(
        SLIDE_MOTION_NOTE,
        &if moving {
            String::new()
        } else {
            slide_motion_text()
        },
    );
    for id in FPS_CONTROLS {
        tb.set_enabled(id, live);
    }
    let glass = s.interface == "glass";
    for id in GLOW_CONTROLS {
        tb.set_enabled(id, glass);
    }
    tb.set_enabled("taskbar_small_icons", glass);
    let sized = tb.item("taskbar_height").is_some();
    let small_bar = crate::appearancepage::small_bar_height(s).filter(|_| sized);
    if let Some(Control::UpDown(u)) = tb.item_mut("taskbar_height").map(|i| &mut i.control) {
        u.set(small_bar.unwrap_or(s.taskbar_height as i32));
    }
    for id in TASKBAR_HEIGHT_CONTROLS {
        tb.set_enabled(id, small_bar.is_none());
    }
    for id in TERMINAL_APPS {
        sheet.pages[Page::Privacy.index()].set_enabled(id, s.clipboard_history);
    }
    for id in SESSION_EXCLUDE {
        sheet.pages[Page::Startup.index()].set_enabled(id, s.session_restore);
    }
    crate::menupage::follow(sheet, s);
    let quality = (REMOTE_QUALITIES[remote_quality_row(&s.remote_quality)].1)();
    let rd = &mut sheet.pages[Page::RemoteDesktop.index()];
    rd.set_text(QUALITY_VALUE, &quality);
    let held = !s.power_locker.trim().is_empty();
    rd.set_text(
        REMOTE_SCREEN_NOTE,
        &if held { locker_note() } else { String::new() },
    );
    follow_screen(rd);
    follow_lock(rd);
    let adv = &mut sheet.pages[Page::Advanced.index()];
    adv.set_enabled(DEBUG_IN_CAPTURES, s.debug_overlay);
    let here = reprisefs::gpucopy::here(s.display_gpu.as_deref());
    show_gpu_copy(adv, s.shm_gpu_copy, here);
    for id in THUMBS_SIZE {
        adv.set_enabled(id, s.thumbnail_cache);
    }
    show_keys(sheet, &s.shortcuts);
    let count = s.layouts().len();
    let picked = layout_selection(sheet);
    // With no layouts of its own the list shows the system's, which an added one goes after.
    let listed = match sheet.pages[Page::Keyboard.index()]
        .item(KB_LAYOUTS)
        .map(|i| &i.control)
    {
        Some(Control::ListBox { list, .. }) => list.items.len(),
        _ => count,
    };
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

/// [`KB_OPTIONS_NOTE`]'s line for `s`, naming layouts as `kb`'s Layouts list does.
fn options_note(kb: &Form, s: &Settings) -> String {
    thread_local! {
        /// The setup last looked at and its answer: this runs at every change on any page.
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
    let Some(Control::ListBox { list, .. }) = kb.item(KB_LAYOUTS).map(|i| &i.control) else {
        return hint();
    };
    let names: Vec<String> = (taken.iter())
        .filter_map(|&k| list.items.get(k).cloned())
        .collect();
    match and_list(&names) {
        Some(layouts) => tr!("pages-bind-compose-key-differs", layouts = layouts),
        None => hint(),
    }
}

/// Fill every note and label that names a key from `binds`: the layout switch keys, the zoom keys,
/// the screen reader's, the launcher's, the 3D switcher's, the overview's, the clipboard history's
/// and the screen recording's.
pub fn show_keys(sheet: &mut PropSheet, binds: &[Shortcut]) {
    let switch = keys_for(binds, "next-layout").map_or_else(
        || tr!("pages-bind-no-key-switches-them"),
        |k| tr!("pages-bind-key-switches-them", keys = k),
    );
    sheet.pages[Page::Keyboard.index()].set_text(KB_SWITCH_NOTE, &escape_mnemonic(&switch));
    crate::magnifierpage::show_keys(&mut sheet.pages[Page::MagnifierFilters.index()], binds);
    let (note, short) = search_note(binds);
    sheet.pages[Page::Search.index()].set_note(SEARCH_NOTE, note, short);
    let sp = &mut sheet.pages[Page::Switcher.index()];
    sp.set_text(FLIP_NOTE, &escape_mnemonic(&flip_note(binds)));
    sp.set_text(OVERVIEW_NOTE, &escape_mnemonic(&overview_note(binds)));
    if let Some(Control::Check { label, .. }) = sheet.pages[Page::Privacy.index()]
        .item_mut(CLIPBOARD_HISTORY)
        .map(|i| &mut i.control)
    {
        *label = clipboard_label(binds);
    }
    let (note, short) = cap::record_note(binds);
    sheet.pages[Page::ScreenCapture.index()].set_note(cap::RECORD_NOTE, note, short);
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
                tr!(
                    "pages-bind-system-default",
                    name = layout.description.to_string()
                )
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
    if let Some(Control::ListBox { list: l, .. }) = sheet.pages[Page::Keyboard.index()]
        .item_mut(KB_LAYOUTS)
        .map(|i| &mut i.control)
    {
        *l = list;
    }
    follow(sheet, s);
}

pub fn layout_selection(sheet: &PropSheet) -> Option<usize> {
    match sheet.pages[Page::Keyboard.index()]
        .item(KB_LAYOUTS)
        .map(|i| &i.control)
    {
        Some(Control::ListBox { list, .. }) => list.selected,
        _ => None,
    }
}

/// Pull the control `id`'s value back into `s`, if it is a bound one.
///
/// Per-control on purpose: an up-down clamps whatever the file held into its
/// range when built, so reading every control back would fold those clamps
/// into the pending state and the next Apply would rewrite a key the user
/// never touched. The app reads back only what it saw a `form::Event::Changed` for.
pub fn read_one(sheet: &PropSheet, id: &str, s: &mut Settings) {
    for b in binds() {
        if b.id() != id {
            continue;
        }
        for page in &sheet.pages {
            let Some(item) = page.item(b.id()) else {
                continue;
            };
            match (&b, &item.control) {
                (Bind::Text(_, at), Control::Edit { edit, .. }) => {
                    *at.get_mut(s) = edit.text().to_string()
                }
                (Bind::Names(_, at) | Bind::Ids(_, at), Control::Edit { edit, .. }) => {
                    *at.get_mut(s) = b.list(edit.text())
                }
                (Bind::Num(_, at), Control::UpDown(u)) => *at.get_mut(s) = u.value() as i64,
                (Bind::Minutes(_, at), Control::UpDown(u)) => {
                    *at.get_mut(s) = i64::from(u.value()) * 60
                }
                (Bind::Flag(_, at), Control::Check { checked, .. }) => *at.get_mut(s) = *checked,
                (Bind::Flag(_, at), Control::Combo(c)) => *at.get_mut(s) = c.selected == 1,
                (Bind::Choice(_, at), Control::Combo(c)) => {
                    if let Some(v) = c.items.get(c.selected) {
                        *at.get_mut(s) = v.stands_for().to_string();
                    }
                }
                (Bind::ChoiceOrDefault(_, at, fixed), Control::Combo(c)) => {
                    if let Some(v) = c.items.get(c.selected) {
                        let t = v.text.as_str();
                        *at.get_mut(s) = fixed
                            .iter()
                            .find(|(_, row)| row() == t)
                            .map_or(t, |(value, _)| *value)
                            .to_string();
                    }
                }
                (Bind::NamedNum(_, at, choices), Control::Combo(c)) => {
                    let value = match choices.get(c.selected) {
                        Some((v, _)) => Some(*v),
                        None => c.items.get(c.selected).and_then(|i| i.text.parse().ok()),
                    };
                    if let Some(v) = value {
                        *at.get_mut(s) = v;
                    }
                }
                (Bind::Named(_, at, choices), Control::Combo(c)) => {
                    let value = match choices.get(c.selected) {
                        Some((v, _)) => Some(v.to_string()),
                        None => c.items.get(c.selected).map(|i| i.text.clone()),
                    };
                    if let Some(v) = value {
                        *at.get_mut(s) = v;
                    }
                }
                (Bind::XkbOption(_, at, pick), Control::Combo(c)) => {
                    let id = match pick.rows.get(c.selected) {
                        Some((v, _)) => Some(v.to_string()),
                        None => c.items.get(c.selected).map(|i| i.text.clone()),
                    };
                    if let Some(id) = id {
                        *at.get_mut(s) = pick.set(at.get(s), &id);
                    }
                }
                (Bind::UseDesktops(_, at), Control::Check { checked, .. }) => {
                    *at.get_mut(s) = match page.item("desktops").map(|i| &i.control) {
                        Some(Control::UpDown(u)) if *checked => u.value() as i64,
                        _ if *checked => DESKTOPS_DEFAULT,
                        _ => 1,
                    }
                }
                (Bind::Water(_, at), Control::Check { checked, .. }) => {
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
                (Bind::WaterStyle(_, at), Control::Combo(c)) => {
                    if at.get(s) != "off"
                        && let Some((v, _)) = WATER_STYLES.get(c.selected)
                    {
                        *at.get_mut(s) = v.to_string();
                    }
                }
                (Bind::Desktops(_, at), Control::UpDown(u)) => *at.get_mut(s) = u.value() as i64,
                (Bind::Track(_, at), Control::TrackBar(t)) => *at.get_mut(s) = t.pos as i64 - 10,
                (Bind::Kelvin(_, at), Control::TrackBar(t)) => {
                    *at.get_mut(s) = KELVIN_MIN + t.pos as i64 * KELVIN_STEP
                }
                (Bind::Radio(_, at, value), Control::Radio { checked: true, .. }) => {
                    *at.get_mut(s) = value.to_string()
                }
                (Bind::Switch(_, at, on, off), Control::Check { checked, .. }) => {
                    *at.get_mut(s) = if *checked { on } else { off }.to_string()
                }
                (Bind::Time(_, at), Control::Time(tf)) => {
                    *at.get_mut(s) = format!("{:02}:{:02}", tf.h, tf.m)
                }
                (Bind::Delay(_, at), Control::TrackBar(t)) => {
                    *at.get_mut(s) = DELAY_MIN + t.pos as i64
                }
                (Bind::Steps(_, at, steps), Control::TrackBar(t)) => {
                    *at.get_mut(s) = steps.value(t.pos)
                }
                (Bind::Quality(_, at), Control::TrackBar(t)) => {
                    if let Some((v, _)) = REMOTE_QUALITIES.get(t.pos) {
                        *at.get_mut(s) = v.to_string();
                    }
                }
                (Bind::Scheme(_, at, own), Control::Combo(c)) => {
                    if let Some(v) = c.items.get(c.selected) {
                        *at.get_mut(s) = if v.text == *own {
                            String::new()
                        } else {
                            v.text.clone()
                        };
                    }
                }
                (Bind::GlassColor(_, at), Control::Combo(c)) => {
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
                (Bind::Contrast(_, at), Control::Combo(c)) => {
                    let picked = c.selected.checked_sub(1);
                    match picked.and_then(|k| reprisekit::glass::contrast::Contrast::ALL.get(k)) {
                        Some(k) => *at.get_mut(s) = k.name().into(),
                        None if crate::appearancepage::contrast_row(at.get(s)) > 0 => {
                            at.get_mut(s).clear()
                        }
                        None => {}
                    }
                }
                (Bind::Level(_, at, first), Control::TrackBar(t)) => {
                    *at.get_mut(s) = t.pos as i64 + first
                }
                (Bind::Hex(_, at), Control::Color(b)) => {
                    let own = at.get(s).is_empty()
                        && b.color == crate::appearancepage::theme(s).colors.background;
                    if !own {
                        let c = b.color;
                        *at.get_mut(s) = format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b);
                    }
                }
                (Bind::Icon(name, at), Control::Check { checked, .. }) => {
                    let icons = crate::model::system_icons_with(at.get(s), name, *checked);
                    *at.get_mut(s) = icons;
                }
                (Bind::Member(_, at, name), Control::Check { checked, .. }) => {
                    let list = at.get_mut(s);
                    let has = list.iter().any(|n| n == name);
                    if *checked && !has {
                        list.push(name.to_string());
                    } else if !*checked {
                        list.retain(|n| n != name);
                    }
                }
                (Bind::Quiet(_, at), Control::Check { checked, .. }) => {
                    let shown = |id| match page.item(id).map(|i| &i.control) {
                        Some(Control::Time(tf)) => Some(format!("{:02}:{:02}", tf.h, tf.m)),
                        _ => None,
                    };
                    *at.get_mut(s) = if *checked {
                        [QUIET_TIMES[1], QUIET_TIMES[3]]
                            .into_iter()
                            .filter_map(shown)
                            .collect()
                    } else {
                        Vec::new()
                    };
                }
                (Bind::QuietTime(_, at, i), Control::Time(tf)) => {
                    if let Some(t) = at.get_mut(s).get_mut(*i) {
                        *t = format!("{:02}:{:02}", tf.h, tf.m);
                    }
                }
                _ => {}
            }
        }
    }
}

/// `text`'s entries apart by commas, trimmed, an empty one kept in its place and the empty ones
/// at the end dropped.
pub(crate) fn names(text: &str) -> Vec<String> {
    let mut list: Vec<String> = text.split(',').map(|s| s.trim().to_string()).collect();
    while list.last().is_some_and(String::is_empty) {
        list.pop();
    }
    list
}

/// The GPU copy check as `here` answers for this machine: greyed while off where the copies
/// can't run, so a ticked one can always be cleared, with the reason under it.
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
