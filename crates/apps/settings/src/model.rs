//! `config.toml` as the sheet sees it: one flat [`Settings`] of every key the pages edit, read from the text and written back with `toml_edit` so comments, key order and untouched tables survive.
//!
//! The defaults are [`repriseconf::config::Config`]'s, the ones the compositor runs with.

use repriseconf::config::{
    FontSmoothing, StartMenuStyle, TaskbarButtons, TitleDoubleClick, parse_contrast,
    parse_subpixel, switcher_size,
};
use reprisekit::glass;
use reprisekit::interface::Interface;

mod choices;
mod fields;
mod io;
mod shortcuts;

pub use choices::*;
pub(crate) use fields::INTERFACE;
#[cfg(test)]
pub use io::keys;
pub use io::{
    copy_keys, keys_apart, keys_in, load, rebase, save, snap_layouts_problem, switch_interface,
    switch_style, validate, without_keys,
};
pub(crate) use repriseconf::fields::text_to_list;
pub use shortcuts::{
    ACTIONS, KEYBINDS, ProgramShortcut, Row, Shortcut, action_text, and_list, check_keys,
    check_program_keys, chord_text, default_chord, default_shortcuts, forget, keys_for,
    program_text, replace, row,
};

/// One output's own wallpaper keys in its `[[outputs]]` entry, spelled as `wallpaper` and
/// `wallpaper_position` are; "" leaves a key out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputWallpaper {
    pub name: String,
    pub wallpaper: String,
    pub position: String,
}

/// Every key the sheet edits, with the compositor's default in place of a
/// key the file leaves out. An empty `task_manager` means the key is
/// absent (the taskbar menu then runs `top` in the terminal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub terminal: String,
    /// `script_terminal`: one of [`SCRIPT_ENDS`]' values.
    pub script_terminal: String,
    /// `script_open`: one of [`SCRIPT_OPENS`]' values.
    pub script_open: String,
    pub confirm_scripts: bool,
    pub task_manager: String,
    pub startmenu_banner: String,
    /// `startmenu_style`: one of [`STARTMENU_STYLES`]' values, by default the
    /// interface's own (`for_interface`).
    pub startmenu_style: String,
    /// `startmenu_places`: the Blue and Glass Start menus' places shown, by name.
    pub startmenu_places: Vec<String>,
    /// `startmenu_power`: one of [`STARTMENU_POWERS`]' values.
    pub startmenu_power: String,
    pub startmenu_programs: i64,
    pub desktop_icons: bool,
    /// `[folders] hide_extensions`: Explorer and the desktop hide a known file type's extension.
    pub hide_extensions: bool,
    pub start_icon: bool,
    /// `[switcher] preview`: a live picture of the selected window in the
    /// icon style.
    pub switcher_preview: bool,
    pub switcher_desktop: bool,
    /// `[switcher] peek`: the selected window shows through while Alt+Tab
    /// is held.
    pub switcher_peek: bool,
    /// `[switcher] flip`: the `flip` bind opens the 3D switcher under
    /// Glass.
    pub switcher_flip: bool,
    pub preview_taskbar: bool,
    /// `[osd] caps_lock` and `num_lock`: the key's on-screen panel when it changes.
    pub osd_caps_lock: bool,
    pub osd_num_lock: bool,
    /// `[osd] layout`: the layout's name on screen when it is switched.
    pub osd_layout: bool,
    /// `[display] auto_rotate`: the built-in screen turns with the machine.
    pub auto_rotate: bool,
    /// `[previews] fps`: how often a live picture is redrawn, 1 to
    /// [`PREVIEW_FPS_MAX`].
    pub previews_fps: i64,
    /// `[switcher] style`: "icons" or "thumbnails".
    pub switcher_style: String,
    /// `[switcher] size`: "small", "medium", "large" or "huge".
    pub switcher_size: String,
    /// `[overview] hot_corner`: "none" or the corner, as [`HOT_CORNERS`]
    /// names them.
    pub hot_corner: String,
    pub screenshot_save: bool,
    /// `[screenshot] delay`: seconds, 0 to [`repriseconf::config::SHOT_DELAY_MAX`].
    pub screenshot_delay: i64,
    /// `[screenshot] screen`: "all" or "pointer".
    pub screenshot_screen: String,
    pub screenshot_record_sound: bool,
    pub screenshot_record_microphone: bool,
    /// `[screenshot] format`, `png_compression` (as [`SHOT_FORMATS`] and [`PNG_COMPRESSIONS`]
    /// name them), `jpg_quality`, `jxl_lossless`, `jxl_quality` and `jxl_effort`.
    pub screenshot_format: String,
    pub screenshot_png_compression: String,
    pub screenshot_jpg_quality: i64,
    pub screenshot_jxl_lossless: bool,
    pub screenshot_jxl_quality: i64,
    pub screenshot_jxl_effort: i64,
    /// `[recording]`'s keys, each named after its key.
    pub recording_codec: String,
    pub recording_encoder: String,
    pub recording_rate: String,
    pub recording_quality: i64,
    pub recording_bitrate: i64,
    pub recording_frame_rate: i64,
    pub recording_keyframe_interval: i64,
    pub recording_audio_codec: String,
    pub recording_audio_bitrate: i64,
    pub recording_audio_vbr: bool,
    pub recording_flac_compression: i64,
    pub clipboard_history: bool,
    /// `[clipboard] trusted_apps`: the Flatpak app ids given the clipboard in the background.
    pub clipboard_trusted: Vec<String>,
    /// `[clipboard] terminal_apps`: app ids a history pick pastes into with Ctrl+Shift+V.
    pub clipboard_terminal_apps: Vec<String>,
    /// `[focus] prompts`: the programs whose password boxes take the keyboard after the user's
    /// input.
    pub focus_prompts: Vec<String>,

    /// `[appearance] interface`: "classic", "blue" or "glass".
    /// [`Settings::for_interface`] leaves it at Classic, the compositor's
    /// default, so the key is written for either of the others.
    pub interface: String,
    /// `[appearance] color_scheme`: a Classic scheme's name or a Blue
    /// variant's; empty for the interface's own.
    pub color_scheme: String,
    /// `[glass] color`: a swatch's name or "#RRGGBB".
    pub glass_color: String,
    /// `[appearance] mode`: one of [`MODES`]' values.
    pub mode: String,
    /// `[appearance] dark_from` and `dark_to`, "19:00": the "hours" mode's local times.
    pub dark_from: String,
    pub dark_to: String,
    /// `[appearance] dark_color_scheme`: the Classic scheme worn while dark; empty for
    /// `CLASSIC_DARK_SCHEME`.
    pub dark_color_scheme: String,
    /// `[glass] material`: one of [`GLASS_MATERIALS`]' values.
    pub glass_material: String,
    /// `[glass] frame`: one of [`GLASS_FRAMES`]' values.
    pub glass_frame: String,
    /// `[glass] style`: one of [`GLASS_STYLES`]' values. [`Settings::for_look`] leaves it at
    /// Glass, so "onyx" is written whenever it is picked.
    pub glass_style: String,
    /// `[glass] notification_style`: one of [`GLASS_NOTIFY_STYLES`]' values.
    pub glass_notification_style: String,
    /// Not a key: `glass_color` as the file had it when it names no
    /// swatch ([`glass_swatch`]), or the colour last picked in the Color
    /// dialog; the Appearance page's Custom row stands for it. Empty for none.
    pub glass_custom: String,
    /// `[glass] intensity`, 0 to 100.
    pub glass_intensity: i64,
    pub glass_transparency: bool,
    /// `[glass] blur`, 1 to `glass::BLUR_MAX`.
    pub glass_blur: i64,
    /// `[glass] streaks`.
    pub glass_streaks: bool,
    pub glass_fast_drag: bool,
    /// `[glass] blur_frames`.
    pub glass_blur_frames: bool,
    /// `[glass] opaque_when_maximized`.
    pub glass_opaque_max: bool,
    /// `[glass] orb_glow`, 0 to 100.
    pub glass_orb_glow: i64,
    /// `[glass] transmission` and `inactive_lift`, read for the sample only (`io::read_glass_optics`).
    pub glass_transmission: [u8; 3],
    pub glass_inactive_lift: u8,
    /// `[wallpaper] image`: a picture's path or a `reprise:` built-in;
    /// empty for none. Blue and Glass default to their own built-in.
    pub wallpaper: String,
    /// `[wallpaper] position`: one of [`POSITIONS`]' values.
    pub wallpaper_position: String,
    /// `[wallpaper] water`: "off" or one of [`WATER_STYLES`]' values.
    pub wallpaper_water: String,
    /// `[drives] on_insert`: one of [`DRIVE_INSERTS`]' values.
    pub drive_insert: String,
    /// `[wallpaper] desktops`: entry n is desktop n's own picture, spelled as `wallpaper` is;
    /// empty for `wallpaper`.
    pub wallpaper_desktops: Vec<String>,
    /// The `[[outputs]]` entries' own `wallpaper` and `wallpaper_position`, in file order.
    pub output_wallpapers: Vec<OutputWallpaper>,
    /// `[wallpaper] slideshow`: the folder whose pictures take turns;
    /// empty shows `wallpaper` alone.
    pub slideshow: String,
    /// `[wallpaper] interval`: minutes per slideshow picture.
    pub slideshow_interval: i64,
    /// `[wallpaper] shuffle`.
    pub slideshow_shuffle: bool,
    /// `[screensaver] name`: a `reprisekit::saver::Kind` name.
    pub saver: String,
    /// `[screensaver]` speed, stars, shapes, cycle_colors, folder and
    /// photo_seconds; `saver_folder` empty is the Pictures folder.
    pub saver_speed: i64,
    pub saver_stars: i64,
    pub saver_shapes: i64,
    pub saver_cycle: bool,
    pub saver_folder: String,
    pub saver_photo_seconds: i64,
    /// `[colors] background`, the desktop colour; empty for the one the
    /// interface and its scheme give.
    pub background: String,
    /// `[colors]`' other entries, name and value, laid over the scheme as the desktop lays
    /// them: read for the Appearance sample, never written.
    pub colors: Vec<(String, String)>,
    /// `system_icons`: the desktop's system icons, in order.
    pub system_icons: Vec<String>,
    /// `desktop_widgets`: the widgets standing on the desktop, by name.
    pub desktop_widgets: Vec<String>,

    /// `[taskbar] buttons`: one of [`TASKBAR_BUTTONS`]' values. It and the
    /// five flags after it default to the file's interface's own; see
    /// [`Settings::for_interface`].
    pub taskbar_buttons: String,
    pub taskbar_pinned: bool,
    pub taskbar_small_icons: bool,
    /// `[taskbar] show_desktop_button`.
    pub taskbar_show_desktop: bool,
    pub taskbar_peek: bool,
    pub taskbar_tray_overflow: bool,
    /// `[taskbar] badges`.
    pub taskbar_badges: bool,
    /// `[taskbar] per_monitor_buttons`.
    pub taskbar_per_monitor: bool,
    /// `[taskbar] all_displays`.
    pub taskbar_all_displays: bool,
    /// `[taskbar] network_meter`.
    pub taskbar_network_meter: bool,
    /// `[taskbar] calendar_events`.
    pub taskbar_calendar_events: bool,
    /// `[notifications] sound`.
    pub notification_sound: bool,
    /// `[notifications] no_balloons` and `no_sounds`: the programs, by key, whose balloons or
    /// sounds are off.
    pub notify_no_balloons: Vec<String>,
    pub notify_no_sounds: Vec<String>,
    /// `[notifications] quiet_hours`: From and To as "HH:MM", empty for none.
    pub quiet_hours: Vec<String>,
    /// `[notifications] auto_dnd`.
    pub auto_dnd: bool,
    /// `[sounds] theme`, `bell`, `events` and `allow_boost`.
    pub sound_theme: String,
    pub bell: bool,
    pub sound_events: bool,
    pub allow_boost: bool,
    /// `[taskbar] position`: one of [`TASKBAR_POSITIONS`]' values, the
    /// bottom under every interface.
    pub taskbar_position: String,
    /// `[taskbar] side_width`: a left or right bar's width, 0 for the interface's own.
    pub taskbar_side_width: i64,
    /// `[taskbar] auto_hide` and its three reveal triggers: off and on
    /// under every interface.
    pub taskbar_auto_hide: bool,
    pub taskbar_reveal_on_edge: bool,
    pub taskbar_reveal_on_keys: bool,
    pub taskbar_reveal_on_attention: bool,
    /// `[taskbar] attention_flash`: seconds a button flashes, 0 to [`ATTENTION_FLASH_MAX`].
    pub taskbar_attention_flash: i64,
    /// `[privacy] recent_files`.
    pub recent_files: bool,
    /// `[privacy] location`: off, every program asking for the location
    /// is refused without a prompt.
    pub location: bool,
    /// `[privacy] capture_border`: the red border around what is shared.
    pub capture_border: bool,
    /// `[debug] overlay`: the stats panel in each screen's corner.
    pub debug_overlay: bool,
    /// `[debug] overlay_in_captures`: screenshots and screen sharing show
    /// the panel too.
    pub debug_overlay_in_captures: bool,
    /// `[launcher] search_files`.
    pub launcher_files: bool,
    /// `[launcher] contents`.
    pub launcher_contents: bool,
    /// `[launcher] windows`.
    pub launcher_windows: bool,
    /// `[launcher] providers`: the search providers by desktop id, in order.
    pub launcher_providers: Vec<String>,
    /// `[launcher] providers_off`.
    pub launcher_providers_off: Vec<String>,
    /// `[thumbnail_cache] enabled` and `max_mb`, the cap in MiB
    /// ([`repriseconf::ThumbnailCache::MAX_MB`]; the up-down clamps a value outside it).
    pub thumbnail_cache: bool,
    pub thumbnail_max_mb: i64,
    /// `[thumbnail_cache] external_thumbnailers`.
    pub external_thumbnailers: bool,
    /// `[storage] low_space_percent`, 0 to [`repriseconf::LOW_SPACE_MAX`]; 0 turns the warning off.
    pub low_space_percent: i64,
    /// `[remote_desktop] port`, `quality` (one of [`REMOTE_QUALITIES`]' values), `frame_rate`
    /// (30, 60, 120 or 144), `encoder` (one of [`REMOTE_ENCODERS`]' values), `sound`,
    /// `lock_on_leave`, `lock_grace_s` (0 to 60), `capture_border`, `laptop_screen` and
    /// `second_client`.
    pub remote_port: i64,
    pub remote_quality: String,
    pub remote_frame_rate: i64,
    pub remote_encoder: String,
    pub remote_sound: bool,
    pub remote_lock_on_leave: bool,
    pub remote_lock_grace_s: i64,
    pub remote_capture_border: bool,
    pub remote_laptop_screen: String,
    pub remote_second_client: String,

    /// `[workspaces] count`, 1 to [`DESKTOPS_MAX`]; 1 turns virtual
    /// desktops off.
    pub desktops: i64,
    /// `[workspaces] animation`: one of [`SWITCH_ANIMATIONS`]' names.
    pub desktop_animation: String,
    pub desktop_animation_ms: i64,
    /// `[workspaces] pager`: one of [`PAGER_MARKS`]' names; only the Glass
    /// taskbar reads it.
    pub pager_mark: String,
    /// `[workspaces] names`: entry n names desktop n, empty for its number.
    pub desktop_names: Vec<String>,
    /// `[workspaces] wheel_on_desktop`.
    pub wheel_on_desktop: bool,
    /// `[windows] remember`.
    pub remember_windows: bool,
    /// `[windows] tabs`.
    pub window_tabs: bool,
    /// `[windows] shake`; "auto" reads as the interface's default.
    pub window_shake: bool,
    /// `[windows] title_double_click`: one of [`TITLE_DOUBLE_CLICKS`]' values.
    pub title_double_click: String,
    /// `[windows] dim_inactive`: percent, 0 off.
    pub dim_inactive: i64,
    /// `[windows] hidden_frame_rate`: frames a second, 0 the refresh rate.
    pub hidden_frame_rate: i64,
    /// `[session] restore`.
    pub session_restore: bool,
    /// `[session] exclude`: app ids never started again, globs allowed.
    pub session_exclude: Vec<String>,
    /// `[session] end_processes`.
    pub session_end_processes: bool,
    /// `[updates] restart_notice`.
    pub restart_notice: bool,
    /// `[display] shm_gpu_copy`.
    pub shm_gpu_copy: bool,
    /// `[display] xwayland_native_scale`.
    pub xwayland_native_scale: bool,
    /// `[display] gpu`, which no page sets: the GPU `shm_gpu_copy` is checked against.
    pub display_gpu: Option<std::path::PathBuf>,

    pub font_family: String,
    pub font_size_px: i64,
    pub font_antialias: bool,
    /// `[fonts] subpixel`, one of `SUBPIXELS`.
    pub font_subpixel: String,
    /// `[fonts] contrast`, one of `CONTRASTS`.
    pub font_contrast: String,
    /// `[fonts] shell_dlg`, the second dialog font; empty for none.
    pub font_shell_dlg: String,
    pub icon_theme: String,
    /// `[toolkits] gtk_theme`: "auto" or a GTK theme's name.
    pub gtk_theme: String,
    /// `[toolkits] qt_platform_theme`: "auto" or a Qt platform theme.
    pub qt_platform_theme: String,
    /// `[toolkits] font_smoothing`, one of `FONT_SMOOTHINGS`.
    pub font_smoothing: String,
    /// `[toolkits] gtk4_colors`: GTK4 and libadwaita programs take the
    /// look's colours.
    pub gtk4_colors: bool,
    /// `[cursor] theme`; empty keeps the session's theme.
    pub cursor_theme: String,
    /// `[cursor] size` in pixels; 0 keeps the session's size.
    pub cursor_size: i64,

    pub frame_width: i64,
    pub caption_height: i64,
    pub taskbar_height: i64,
    pub menu_shadow: i64,
    pub menu_hover_ms: i64,
    pub menu_fade_ms: i64,
    /// `[effects] menu_animation`: one of [`MENU_ANIMATIONS`]' names.
    pub menu_animation: String,
    pub window_animation: bool,
    pub window_open_ms: i64,
    pub window_close_ms: i64,
    pub hover_fade: bool,
    pub hover_in_ms: i64,
    pub hover_out_ms: i64,
    pub taskbar_slide: bool,
    pub session_fade: bool,
    pub logon_animation: bool,
    pub peek_fade: bool,
    pub tooltip_fade: bool,
    pub preview_fade: bool,
    pub switcher_fade: bool,
    pub switcher_glide: bool,
    pub minimize_animation: bool,
    pub task_button_slide: bool,
    /// `[effects] reduce_motion`, on two pages: Effects and Magnifier and Filters.
    pub reduce_motion: bool,
    pub double_click_ms: i64,

    pub kb_layout: String,
    pub kb_variant: String,
    pub kb_model: String,
    pub kb_options: String,
    pub repeat_rate: i64,
    pub repeat_delay: i64,
    pub layout_per_window: bool,
    /// `[shortcut_overlay] enabled` and `delay_ms`.
    pub shortcut_overlay: bool,
    pub shortcut_overlay_ms: i64,

    pub standby: String,
    pub poweroff: String,
    pub reboot: String,
    pub hibernate: String,
    pub lock_on_sleep: bool,
    /// `[power] locker`, read only: the Remote Desktop page greys its Lock radio while it is set.
    pub power_locker: String,

    pub lock_after: i64,
    pub blank_after: i64,
    pub lock_fade: i64,
    /// `[lock] away_device`, an address or object path; empty is off.
    pub away_device: String,
    pub away_after_s: i64,
    /// `[lock] media`: one of [`LOCK_MEDIA`]'s names.
    pub lock_media: String,

    /// libinput's -1..1 speed in tenths, -10..=10, so the trackbar's steps
    /// and `Eq` both work.
    pub mouse_speed: i64,
    pub mouse_accel: bool,
    pub mouse_natural: bool,
    /// Scroll speed in tenths, like the pointer speeds.
    pub mouse_scroll_speed: i64,
    pub mouse_middle: bool,
    pub mouse_left_handed: bool,
    pub touchpad_speed: i64,
    pub touchpad_accel: bool,
    pub touchpad_natural: bool,
    pub touchpad_left_handed: bool,
    pub touchpad_scroll_speed: i64,
    pub touchpad_enabled: bool,
    pub disable_with_mouse: bool,
    /// `[touchpad] click_method`: [`CLICK_METHODS`]' values.
    pub click_method: String,
    pub tap_to_click: bool,
    pub two_finger_scroll: bool,
    pub two_finger_tap_right_click: bool,
    pub disable_while_typing: bool,
    pub gestures_enabled: bool,
    /// `[gestures] fingers`: [`GESTURE_FINGERS`]' values.
    pub gesture_fingers: i64,

    pub snap_enabled: bool,
    /// `[window_snapping] picker`: the snap layouts on a resting maximize
    /// button.
    pub snap_picker: bool,
    /// `[window_snapping] bar`: the snap layouts in a bar at the top while
    /// a title bar is dragged toward it.
    pub snap_bar: bool,
    /// `[window_snapping] layouts`: the specs apart by spaces or commas,
    /// empty for the built-in six.
    pub snap_layouts: String,
    /// `[window_snapping] distance`: px from a screen edge where a drag snaps.
    pub snap_distance: i64,

    pub nl_enabled: bool,
    /// Kelvin at night.
    pub nl_temperature: i64,
    /// `sun` or `fixed`.
    pub nl_schedule: String,
    /// "21:00": the fixed schedule's local times.
    pub nl_from: String,
    pub nl_to: String,

    pub sticky_keys: bool,
    pub sticky_lock: bool,
    pub sticky_two_keys_off: bool,
    pub slow_keys: bool,
    /// Tenths of a second, 3 to 20.
    pub slow_keys_delay: i64,
    pub bounce_keys: bool,
    /// Tenths of a second, 1 to 20.
    pub bounce_keys_delay: i64,
    pub key_shortcuts: bool,
    pub high_contrast_shortcut: bool,
    pub mouse_keys: bool,
    pub mouse_keys_num_lock: bool,
    /// Pixels a second.
    pub mouse_keys_speed: i64,
    /// Tenths of a second, 0 to 50.
    pub mouse_keys_acceleration: i64,
    /// Percent, one of `TEXT_SIZES`.
    pub text_size: i64,
    /// `[accessibility] visual_bell`: one of [`VISUAL_BELLS`]' values.
    pub visual_bell: String,
    pub locate_pointer: bool,

    /// `[accessibility] color_filter`: a `colorfilter::Filter` name.
    pub color_filter: String,
    /// Percent, 0 to 100.
    pub color_filter_intensity: i64,
    /// `pointer` or `pointer+focus`.
    pub magnifier_follow: String,

    /// Every bind the compositor runs with: the file's `[[keybinds]]`
    /// layered over the defaults. Saved as the entries that differ from them.
    pub shortcuts: Vec<Shortcut>,
    /// `[[global_shortcuts]]` and `[portal] shortcuts_denied`: written by
    /// reprise-portal; the sheet edits keys and forgets programs.
    pub programs: Vec<ProgramShortcut>,
    pub denied: Vec<String>,

    /// The Start menu tree: the file's `[[startmenu]]`, else the default menu with its
    /// `[[startmenu_changes]]` made.
    pub startmenu: Vec<crate::startmenu::Entry>,

    /// `[[tablet_pads]]`' own keys, in file order; none by default.
    pub tablet_pads: Vec<crate::tabletpage::PadEntry>,

    /// `[[window_rules]]` in file order; none by default.
    pub window_rules: Vec<crate::windowrules::Rule>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings::for_interface("classic")
    }
}

/// [`Settings::for_look`], built once per interface and Glass style for the code that runs on
/// each event.
pub fn defaults(interface: &str, style: &str) -> &'static Settings {
    const LOOKS: usize = 3 * glass::Style::ALL.len();
    static BUILT: [std::sync::OnceLock<Settings>; LOOKS] =
        [const { std::sync::OnceLock::new() }; LOOKS];
    let i = Interface::parse(interface).unwrap_or(Interface::Classic);
    let st = glass::Style::parse(style).unwrap_or_default();
    let at = match i {
        Interface::Classic => 0,
        Interface::Blue => 1,
        Interface::Glass => 2,
    } * glass::Style::ALL.len()
        + glass::Style::ALL.iter().position(|v| *v == st).unwrap_or(0);
    BUILT[at].get_or_init(|| Settings::for_look(i.as_str(), st.as_str()))
}

/// The value `choices` lists for `v`, as `parse` reads the values.
fn named<T: PartialEq>(choices: &Choices, parse: impl Fn(&str) -> Option<T>, v: &T) -> String {
    (choices.iter())
        .find(|(name, _)| parse(name).as_ref() == Some(v))
        .map(|(name, _)| name.to_string())
        .expect("every default is one of the sheet's choices")
}

fn tenths(v: f64) -> i64 {
    (v * 10.0).round() as i64
}

impl Settings {
    /// The `[thumbnail_cache]` table, which pictures' thumbnails are made through.
    pub fn thumbnail_setting(&self) -> repriseconf::ThumbnailCache {
        repriseconf::ThumbnailCache {
            enabled: self.thumbnail_cache,
            max_mb: u32::try_from(self.thumbnail_max_mb).unwrap_or(0),
            external_thumbnailers: self.external_thumbnailers,
        }
    }

    /// [`Settings::for_look`] under the Glass style.
    pub fn for_interface(interface: &str) -> Settings {
        Settings::for_look(interface, "")
    }

    /// The defaults under `[appearance] interface` = `interface` and `[glass] style` = `style`:
    /// the compositor's own ([`repriseconf::config::Config::default_for_style`]), with the
    /// wallpaper as the file names it. `interface` itself stays Classic's and `glass_style`
    /// Glass, the compositor's defaults, so either key is written when it differs.
    pub fn for_look(interface: &str, style: &str) -> Settings {
        let interface = Interface::parse(interface).unwrap_or(Interface::Classic);
        let style = glass::Style::parse(style).unwrap_or_default();
        let c = repriseconf::config::Config::default_for_style(interface, style);
        let m = &c.theme.metrics;
        let fonts = &c.theme.fonts;
        let a = &c.accessibility;
        let fx = &c.effects;
        let remote = repriseconf::remote::RemoteDesktop::default();
        let shot = &c.screenshot;
        let rec = repriseconf::recording::Recording::default();
        let hhmm = |min: u32| format!("{:02}:{:02}", min / 60, min % 60);
        Settings {
            terminal: c.terminal.clone(),
            script_terminal: named(
                SCRIPT_ENDS,
                reprisefs::program::ScriptEnd::parse,
                &c.script_terminal,
            ),
            script_open: named(
                SCRIPT_OPENS,
                reprisefs::program::ScriptOpen::parse,
                &c.script_open,
            ),
            confirm_scripts: c.confirm_scripts,
            task_manager: c.task_manager.clone().unwrap_or_default(),
            startmenu_banner: c.startmenu_banner.clone(),
            startmenu_style: named(STARTMENU_STYLES, StartMenuStyle::parse, &c.startmenu_style),
            startmenu_places: (c.startmenu_places.iter())
                .map(|p| p.name().into())
                .collect(),
            startmenu_power: named(
                STARTMENU_POWERS,
                reprisekit::startpanel::PowerButton::from_name,
                &c.startmenu_power,
            ),
            startmenu_programs: c.startmenu_programs.into(),
            desktop_icons: c.desktop_icons,
            hide_extensions: c.folders.hide_extensions,
            start_icon: c.start_icon,
            switcher_preview: c.switcher.preview,
            switcher_desktop: c.switcher.desktop,
            switcher_peek: c.switcher.peek,
            switcher_flip: c.switcher.flip,
            preview_taskbar: c.previews.taskbar,
            osd_caps_lock: c.osd.caps_lock,
            osd_num_lock: c.osd.num_lock,
            osd_layout: c.osd.layout,
            auto_rotate: c.auto_rotate,
            previews_fps: c.previews.fps.into(),
            switcher_style: named(SWITCHER_STYLES, |v| v.parse().ok(), &c.switcher.style),
            switcher_size: named(SWITCHER_SIZES, switcher_size, &c.switcher.size),
            hot_corner: c.hot_corner.name().into(),
            screenshot_save: c.screenshot.save,
            screenshot_delay: shot.delay.into(),
            screenshot_screen: shot.screen.name().into(),
            screenshot_record_sound: c.screenshot.record_sound,
            screenshot_record_microphone: c.screenshot.record_microphone,
            screenshot_format: shot.format.extension().into(),
            screenshot_png_compression: shot.png_compression.name().into(),
            screenshot_jpg_quality: shot.jpg_quality.into(),
            screenshot_jxl_lossless: shot.jxl_lossless,
            screenshot_jxl_quality: shot.jxl_quality.into(),
            screenshot_jxl_effort: shot.jxl_effort.into(),
            recording_codec: rec.codec.name().into(),
            recording_encoder: rec.encoder.name().into(),
            recording_rate: rec.rate.name().into(),
            recording_quality: rec.quality.into(),
            recording_bitrate: rec.bitrate.into(),
            recording_frame_rate: rec.frame_rate.into(),
            recording_keyframe_interval: rec.keyframe_interval.into(),
            recording_audio_codec: rec.audio_codec.name().into(),
            recording_audio_bitrate: rec.audio_bitrate.into(),
            recording_audio_vbr: rec.audio_vbr,
            recording_flac_compression: rec.flac_compression.into(),
            clipboard_history: c.clipboard.history,
            clipboard_trusted: c.clipboard.trusted_apps.clone(),
            clipboard_terminal_apps: c.clipboard.terminal_apps.clone(),
            focus_prompts: c.focus.prompts.clone(),

            interface: Interface::Classic.as_str().into(),
            color_scheme: c.color_scheme.clone().unwrap_or_default(),
            glass_color: reprisekit::glass::swatch_name(c.glass.color)
                .expect("the default glass colour is a swatch")
                .into(),
            mode: c.mode.mode.as_str().into(),
            dark_from: hhmm(c.mode.from),
            dark_to: hhmm(c.mode.to),
            dark_color_scheme: c.dark_color_scheme.clone().unwrap_or_default(),
            glass_material: c.glass.material.as_str().into(),
            glass_frame: c.glass.frame.as_str().into(),
            glass_style: glass::Style::default().as_str().into(),
            glass_notification_style: c.glass.notification.as_str().into(),
            glass_custom: String::new(),
            glass_intensity: c.glass.intensity.into(),
            glass_transparency: c.glass.transparency,
            glass_blur: c.glass.blur.into(),
            glass_streaks: c.glass.streaks,
            glass_fast_drag: c.glass.fast_drag,
            glass_blur_frames: c.glass.blur_frames,
            glass_opaque_max: c.glass.opaque_when_maximized,
            glass_orb_glow: c.glass.orb_glow.into(),
            glass_transmission: c.glass.transmission,
            glass_inactive_lift: c.glass.inactive_lift,
            // The built-in as the file names it; the config holds its tinted variant.
            wallpaper: reprisekit::interfaces::default_wallpaper(interface)
                .map(|b| b.uri())
                .unwrap_or_default(),
            wallpaper_position: named(
                POSITIONS,
                reprisekit::wallpaper::Position::parse,
                &c.wallpaper.position,
            ),
            wallpaper_water: c.wallpaper.water.name().into(),
            drive_insert: repriseconf::DRIVES_ON_INSERT.into(),
            wallpaper_desktops: Vec::new(),
            output_wallpapers: Vec::new(),
            slideshow: String::new(),
            slideshow_interval: c.wallpaper.interval.into(),
            slideshow_shuffle: c.wallpaper.shuffle,
            saver: c.screensaver.kind.name().into(),
            saver_speed: c.screensaver.options.speed.into(),
            saver_stars: c.screensaver.options.stars.into(),
            saver_shapes: c.screensaver.options.shapes.into(),
            saver_cycle: c.screensaver.options.cycle_colors,
            saver_folder: String::new(),
            saver_photo_seconds: c.screensaver.options.photo_seconds.into(),
            background: String::new(),
            colors: Vec::new(),
            system_icons: c.system_icons.clone(),
            desktop_widgets: c.desktop_widgets.iter().map(|k| k.name().into()).collect(),

            taskbar_buttons: named(TASKBAR_BUTTONS, TaskbarButtons::parse, &c.taskbar.buttons),
            taskbar_pinned: c.taskbar.pinned,
            taskbar_small_icons: c.taskbar.small_icons,
            taskbar_show_desktop: c.taskbar.show_desktop_button,
            taskbar_peek: c.taskbar.peek,
            taskbar_tray_overflow: c.taskbar.tray_overflow,
            taskbar_badges: c.taskbar.badges,
            taskbar_per_monitor: c.taskbar.per_monitor_buttons,
            taskbar_all_displays: c.taskbar.all_displays,
            taskbar_network_meter: c.taskbar.network_meter,
            taskbar_calendar_events: c.taskbar.calendar_events,
            notification_sound: c.notifications.sound,
            notify_no_balloons: c.notifications.no_balloons.clone(),
            notify_no_sounds: c.notifications.no_sounds.clone(),
            quiet_hours: (c.notifications.quiet_hours)
                .map(|(f, t)| vec![hhmm(f), hhmm(t)])
                .unwrap_or_default(),
            auto_dnd: c.notifications.auto_dnd,
            sound_theme: c.sounds.theme.clone(),
            bell: c.sounds.bell,
            sound_events: c.sounds.events,
            allow_boost: c.sounds.allow_boost,
            taskbar_position: c.taskbar.position.name().into(),
            taskbar_side_width: c.taskbar.side_width.into(),
            taskbar_auto_hide: c.taskbar.auto_hide,
            taskbar_reveal_on_edge: c.taskbar.reveal_on_edge,
            taskbar_reveal_on_keys: c.taskbar.reveal_on_keys,
            taskbar_reveal_on_attention: c.taskbar.reveal_on_attention,
            taskbar_attention_flash: c.taskbar.attention_flash.into(),
            recent_files: c.recent_files,
            location: c.location,
            capture_border: c.capture_border,
            debug_overlay: c.debug.overlay,
            debug_overlay_in_captures: c.debug.overlay_in_captures,
            launcher_files: c.launcher_files,
            launcher_contents: c.launcher_contents,
            launcher_windows: c.launcher_windows,
            launcher_providers: c.launcher_providers.clone(),
            launcher_providers_off: c.launcher_providers_off.clone(),
            thumbnail_cache: repriseconf::ThumbnailCache::DEFAULT.enabled,
            thumbnail_max_mb: repriseconf::ThumbnailCache::DEFAULT.max_mb as i64,
            external_thumbnailers: repriseconf::ThumbnailCache::DEFAULT.external_thumbnailers,
            low_space_percent: repriseconf::LOW_SPACE_PERCENT.into(),
            remote_port: remote.port.into(),
            remote_quality: remote.quality.name().into(),
            remote_frame_rate: remote.frame_rate.into(),
            remote_encoder: remote.encoder.name().into(),
            remote_sound: remote.sound,
            remote_lock_on_leave: remote.lock_on_leave,
            remote_lock_grace_s: remote.lock_grace_s.into(),
            remote_capture_border: remote.capture_border,
            remote_laptop_screen: remote.laptop_screen.name().into(),
            remote_second_client: remote.second_client.name().into(),

            desktops: c.workspaces as i64,
            desktop_animation: c.workspace_animation.style.name().into(),
            desktop_animation_ms: c.workspace_animation.ms.into(),
            pager_mark: c.pager_mark.name().into(),
            wheel_on_desktop: c.wheel_on_desktop,
            desktop_names: c.workspace_names.clone(),
            remember_windows: c.remember_windows,
            window_tabs: c.window_tabs,
            window_shake: c.window_shake,
            title_double_click: named(
                TITLE_DOUBLE_CLICKS,
                TitleDoubleClick::parse,
                &c.title_double_click,
            ),
            dim_inactive: c.dim_inactive.into(),
            hidden_frame_rate: c.hidden_frame_rate.into(),
            session_restore: c.session.restore,
            session_exclude: c.session.exclude.clone(),
            session_end_processes: c.session.end_processes,
            restart_notice: c.restart_notice,
            shm_gpu_copy: c.shm_gpu_copy,
            xwayland_native_scale: c.xwayland_native_scale,
            display_gpu: c.gpu.clone(),

            font_family: fonts.family.join(", "),
            font_size_px: fonts.size_px.into(),
            font_antialias: fonts.antialias,
            font_subpixel: named(SUBPIXELS, parse_subpixel, &c.subpixel),
            font_contrast: named(CONTRASTS, parse_contrast, &c.text_contrast),
            font_shell_dlg: fonts.shell_dlg.clone().unwrap_or_default(),
            icon_theme: c.icons.theme.clone(),
            gtk_theme: c.toolkits.gtk_theme.clone(),
            qt_platform_theme: c.toolkits.qt_platform_theme.clone(),
            font_smoothing: named(
                FONT_SMOOTHINGS,
                FontSmoothing::parse,
                &c.toolkits.font_smoothing,
            ),
            gtk4_colors: c.toolkits.gtk4_colors,
            cursor_theme: c.cursor.theme.clone(),
            cursor_size: c.cursor.size.into(),

            frame_width: m.frame_width.into(),
            caption_height: m.caption_height.into(),
            taskbar_height: m.taskbar_height.into(),
            menu_shadow: m.menu_shadow.into(),
            menu_hover_ms: m.menu_hover_ms.into(),
            menu_fade_ms: m.menu_fade_ms.into(),
            menu_animation: fx.menu_animation.name().into(),
            window_animation: fx.window_animation,
            window_open_ms: fx.window_open_ms.into(),
            window_close_ms: fx.window_close_ms.into(),
            hover_fade: fx.hover_fade,
            hover_in_ms: fx.hover_in_ms.into(),
            hover_out_ms: fx.hover_out_ms.into(),
            taskbar_slide: fx.taskbar_slide,
            session_fade: fx.session_fade,
            logon_animation: fx.logon_animation,
            peek_fade: fx.peek_fade,
            tooltip_fade: fx.tooltip_fade,
            preview_fade: fx.preview_fade,
            switcher_fade: fx.switcher_fade,
            switcher_glide: fx.switcher_glide,
            minimize_animation: fx.minimize_animation,
            task_button_slide: fx.task_button_slide,
            reduce_motion: fx.reduce_motion,
            double_click_ms: m.double_click_ms.into(),

            kb_layout: c.keyboard.layout.clone(),
            kb_variant: c.keyboard.variant.clone(),
            kb_model: c.keyboard.model.clone(),
            kb_options: c.keyboard.options.clone(),
            repeat_rate: c.keyboard.repeat_rate.into(),
            repeat_delay: c.keyboard.repeat_delay.into(),
            layout_per_window: c.keyboard.layout_per_window,
            shortcut_overlay: c.shortcut_overlay.enabled,
            shortcut_overlay_ms: c.shortcut_overlay.delay_ms.into(),

            standby: c.power.standby.clone(),
            poweroff: c.power.poweroff.clone(),
            reboot: c.power.reboot.clone(),
            hibernate: c.power.hibernate.clone(),
            lock_on_sleep: c.power.lock_on_sleep,
            power_locker: c.power.locker.clone(),

            lock_after: c.idle.lock_after.into(),
            blank_after: c.idle.blank_after.into(),
            lock_fade: c.idle.lock_fade.into(),
            away_device: c.lock.away_device.clone(),
            away_after_s: c.lock.away_after_s.into(),
            lock_media: c.lock.media.name().into(),

            mouse_speed: tenths(c.mouse.speed),
            mouse_accel: c.mouse.acceleration,
            mouse_natural: c.mouse.natural_scroll,
            mouse_scroll_speed: tenths(c.mouse.scroll_speed),
            mouse_middle: c.mouse.middle_emulation,
            mouse_left_handed: c.mouse.left_handed,
            touchpad_speed: tenths(c.touchpad.pointer.speed),
            touchpad_accel: c.touchpad.pointer.acceleration,
            touchpad_natural: c.touchpad.pointer.natural_scroll,
            touchpad_left_handed: c.touchpad.pointer.left_handed,
            touchpad_scroll_speed: tenths(c.touchpad.pointer.scroll_speed),
            touchpad_enabled: c.touchpad.enabled,
            disable_with_mouse: c.touchpad.disable_with_mouse,
            click_method: c.touchpad.click_method.name().into(),
            tap_to_click: c.touchpad.tap_to_click,
            two_finger_scroll: c.touchpad.two_finger_scroll,
            two_finger_tap_right_click: c.touchpad.two_finger_tap_right_click,
            disable_while_typing: c.touchpad.disable_while_typing,
            gestures_enabled: c.gestures.enabled,
            gesture_fingers: c.gestures.fingers.into(),

            snap_enabled: c.window_snapping.enabled,
            snap_picker: c.window_snapping.picker,
            snap_bar: c.window_snapping.bar,
            snap_layouts: String::new(),
            snap_distance: c.window_snapping.distance.into(),

            nl_enabled: c.night_light.enabled,
            nl_temperature: c.night_light.temperature.into(),
            nl_schedule: c.night_light.schedule.name().into(),
            nl_from: hhmm(c.night_light.from),
            nl_to: hhmm(c.night_light.to),

            sticky_keys: a.sticky_keys,
            sticky_lock: a.sticky_lock,
            sticky_two_keys_off: a.sticky_two_keys_off,
            slow_keys: a.slow_keys,
            slow_keys_delay: (a.slow_keys_delay / 100).into(),
            bounce_keys: a.bounce_keys,
            bounce_keys_delay: (a.bounce_keys_delay / 100).into(),
            key_shortcuts: a.shortcuts,
            high_contrast_shortcut: a.high_contrast_shortcut,
            mouse_keys: a.mouse_keys,
            mouse_keys_num_lock: a.mouse_keys_num_lock,
            mouse_keys_speed: a.mouse_keys_speed.into(),
            mouse_keys_acceleration: (a.mouse_keys_acceleration / 100).into(),
            text_size: a.text_size.into(),
            visual_bell: a.visual_bell.name().into(),
            locate_pointer: a.locate_pointer,

            color_filter: a.color_filter.name().into(),
            color_filter_intensity: a.color_filter_intensity.into(),
            magnifier_follow: a.magnifier_follow.name().into(),

            shortcuts: default_shortcuts(),
            programs: Vec::new(),
            denied: Vec::new(),
            startmenu: crate::startmenu::default_menu(),
            tablet_pads: Vec::new(),
            window_rules: Vec::new(),
        }
    }

    pub fn layouts(&self) -> Vec<(String, String)> {
        reprisefs::xkb::split(&self.kb_layout, &self.kb_variant)
    }

    fn set_layouts(&mut self, pairs: &[(String, String)]) {
        (self.kb_layout, self.kb_variant) = reprisefs::xkb::join(pairs);
    }

    /// Add a layout after the others. The first one added to an empty list, which types with
    /// `system`, keeps `system` in front of it.
    pub fn add_layout(&mut self, layout: &str, variant: &str, system: &[(String, String)]) -> bool {
        let mut pairs = self.layouts();
        let added = (layout.to_string(), variant.to_string());
        if pairs.is_empty() && system != [added.clone()] {
            pairs.extend_from_slice(system);
        }
        if pairs.len() >= reprisefs::xkb::MAX_LAYOUTS {
            return false;
        }
        pairs.push(added);
        self.set_layouts(&pairs);
        true
    }

    pub fn remove_layout(&mut self, i: usize) {
        let mut pairs = self.layouts();
        if i < pairs.len() {
            pairs.remove(i);
            self.set_layouts(&pairs);
        }
    }

    pub fn move_layout_up(&mut self, i: usize) -> bool {
        let mut pairs = self.layouts();
        if i == 0 || i >= pairs.len() {
            return false;
        }
        pairs.swap(i - 1, i);
        self.set_layouts(&pairs);
        true
    }

    pub fn move_layout_down(&mut self, i: usize) -> bool {
        self.move_layout_up(i + 1)
    }
}

#[cfg(test)]
mod tests;
