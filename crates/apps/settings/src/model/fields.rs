use super::{OutputWallpaper, ProgramShortcut, Shortcut, default_shortcuts};
use repriseconf::{Key, key as k, lens};
use reprisekit::glass;
use reprisekit::interface::Interface;

pub(crate) type Field = repriseconf::fields::Field<Settings>;

pub(crate) const INTERFACE: Key = k("appearance", "interface");
pub(crate) const GLASS_STYLE: Key = k("glass", "style");

/// What each kind of [`Field`] holds.
mod held {
    pub type Text = String;
    pub type List = String;
    pub type Words = String;
    pub type Int = i64;
    pub type Tenths = i64;
    pub type Flag = bool;
    pub type Names = Vec<String>;
    pub type Strings = Vec<String>;
    pub type Set = Vec<String>;
}

/// A row is `name: Kind("table", "key") = default;`, and [`super::save`] writes the keys in the
/// order of the rows. `loose` holds the fields that [`super::load`] and it handle on their own.
macro_rules! settings {
    (
        for_look($($arg:tt)*) { $($head:tt)* }
        loose { $($(#[$of:meta])* $loose:ident: $ty:ty = $value:expr;)* }
        $(
            $(#[$doc:meta])*
            $name:ident: $kind:ident($table:literal, $key:literal $(, $range:tt)?) = $default:expr;
        )*
    ) => {
        /// Every key the sheet edits, with the compositor's default in place of a key the file
        /// leaves out.
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct Settings {
            $($(#[$doc])* pub $name: held::$kind,)*
            $($(#[$of])* pub $loose: $ty,)*
        }

        impl Settings {
            /// As `Config::default_for_style` has them, the wallpaper as the file names it.
            pub fn for_look($($arg)*) -> Settings {
                $($head)*
                Settings { $($name: $default.into(),)* $($loose: $value,)* }
            }
        }

        pub(crate) static FIELDS: &[Field] =
            &[$(Field::$kind(k($table, $key), lens!($name) $(, $range)?),)*];
    };
}

fn tenths(v: f64) -> i64 {
    (v * 10.0).round() as i64
}

settings! {
    for_look(interface: &str, style: &str) {
        let interface = Interface::named(interface).unwrap_or(Interface::Classic);
        let style = glass::Style::named(style).unwrap_or_default();
        let c = repriseconf::config::Config::default_for_style(interface, style);
        let m = &c.theme.metrics;
        let fonts = &c.theme.fonts;
        let a = &c.accessibility;
        let fx = &c.effects;
        let shot = &c.screenshot;
        let rec = repriseconf::recording::Recording::default();
        let remote = repriseconf::remote::RemoteDesktop::default();
        let thumbs = repriseconf::ThumbnailCache::DEFAULT;
        let hhmm = |min: u32| format!("{:02}:{:02}", min / 60, min % 60);
    }

    loose {
        /// Not a key: `glass_color` when it names no swatch ([`glass_swatch`]), or the colour last
        /// picked in the Color dialog; the Appearance page's Custom row stands for it.
        glass_custom: String = String::new();
        /// The `[[outputs]]` entries' own `wallpaper` and `wallpaper_position`, in file order.
        output_wallpapers: Vec<OutputWallpaper> = Vec::new();
        /// `[colors]`' other entries, name and value: read for the Appearance sample, never
        /// written.
        colors: Vec<(String, String)> = Vec::new();
        /// `[display] gpu`, which no page sets: the GPU `shm_gpu_copy` is checked against.
        display_gpu: Option<std::path::PathBuf> = c.gpu.clone();
        /// `[power] locker`, read only: the Remote Desktop page greys its Lock radio while it is
        /// set.
        power_locker: String = c.power.locker.clone();
        /// `[idle.battery] blank_after` and `lock_after`, read only: Screen Saver and Lock shows
        /// them, in seconds.
        battery_idle: [Option<i64>; 2] = [None; 2];
        /// The file's `[[keybinds]]` over the defaults, saved as the entries that differ from them.
        shortcuts: Vec<Shortcut> = default_shortcuts();
        /// `[[global_shortcuts]]` and `[portal] shortcuts_denied`, written by reprise-portal; the
        /// sheet edits keys and forgets programs.
        programs: Vec<ProgramShortcut> = Vec::new();
        denied: Vec<String> = Vec::new();
        /// The file's `[[startmenu]]`, else the default menu with its `[[startmenu_changes]]` made.
        startmenu: Vec<crate::startmenu::Entry> = crate::startmenu::default_menu();
        /// `[[tablet_pads]]`' own keys, in file order; none by default.
        tablet_pads: Vec<crate::tabletpage::PadEntry> = Vec::new();
        /// `[[window_rules]]` in file order; none by default.
        window_rules: Vec<crate::windowrules::Rule> = Vec::new();
    }

    terminal: Text("", "terminal") = c.terminal.clone();
    script_terminal: Text("", "script_terminal") = c.script_terminal.name();
    script_open: Text("", "script_open") = c.script_open.name();
    confirm_scripts: Flag("", "confirm_scripts") = c.confirm_scripts;
    task_manager: Text("", "task_manager") = c.task_manager.clone().unwrap_or_default();
    startmenu_banner: Text("", "startmenu_banner") = c.startmenu_banner.clone();
    startmenu_style: Text("", "startmenu_style") = c.startmenu_style.name();
    /// The Blue and Glass Start menus' places shown, by name.
    startmenu_places: Set("", "startmenu_places") =
        (c.startmenu_places.iter()).map(|p| p.name().into()).collect::<Vec<String>>();
    startmenu_power: Text("", "startmenu_power") = c.startmenu_power.name();
    startmenu_programs: Int("", "startmenu_programs") = c.startmenu_programs;
    desktop_icons: Flag("", "desktop_icons") = c.desktop_icons;
    desktop_thumbnails: Flag("", "desktop_thumbnails") = c.desktop_thumbnails;
    hide_extensions: Flag("folders", "hide_extensions") = c.folders.hide_extensions;
    start_icon: Flag("", "start_icon") = c.start_icon;
    preview_taskbar: Flag("previews", "taskbar") = c.previews.taskbar;
    osd_caps_lock: Flag("osd", "caps_lock") = c.osd.caps_lock;
    osd_num_lock: Flag("osd", "num_lock") = c.osd.num_lock;
    osd_layout: Flag("osd", "layout") = c.osd.layout;
    auto_rotate: Flag("display", "auto_rotate") = c.auto_rotate;
    /// How often a live picture is redrawn a second.
    previews_fps: Int("previews", "fps") = c.previews.fps;
    switcher_style: Text("switcher", "style") = c.switcher.style.name();
    switcher_size: Text("switcher", "size") = c.switcher.size.name();
    /// A live picture of the selected window in the icon style.
    switcher_preview: Flag("switcher", "preview") = c.switcher.preview;
    switcher_desktop: Flag("switcher", "desktop") = c.switcher.desktop;
    /// The selected window shows through while Alt+Tab is held.
    switcher_peek: Flag("switcher", "peek") = c.switcher.peek;
    /// The `flip` bind opens the 3D switcher under Glass.
    switcher_flip: Flag("switcher", "flip") = c.switcher.flip;
    hot_corner: Text("overview", "hot_corner") = c.hot_corner.name();
    screenshot_save: Flag("screenshot", "save") = c.screenshot.save;
    /// Seconds, 0 to [`repriseconf::config::SHOT_DELAY_MAX`].
    screenshot_delay: Int("screenshot", "delay") = shot.delay;
    screenshot_screen: Text("screenshot", "screen") = shot.screen.name();
    screenshot_record_sound: Flag("screenshot", "record_sound") = c.screenshot.record_sound;
    screenshot_record_microphone: Flag("screenshot", "record_microphone") =
        c.screenshot.record_microphone;
    screenshot_format: Text("screenshot", "format") = shot.format.name();
    screenshot_png_compression: Text("screenshot", "png_compression") = shot.png_compression.name();
    screenshot_jpg_quality: Int("screenshot", "jpg_quality") = shot.jpg_quality;
    screenshot_jxl_lossless: Flag("screenshot", "jxl_lossless") = shot.jxl_lossless;
    screenshot_jxl_quality: Int("screenshot", "jxl_quality") = shot.jxl_quality;
    screenshot_jxl_effort: Int("screenshot", "jxl_effort") = shot.jxl_effort;
    recording_codec: Text("recording", "codec") = rec.codec.name();
    recording_encoder: Text("recording", "encoder") = rec.encoder.name();
    recording_rate: Text("recording", "rate") = rec.rate.name();
    recording_quality: Int("recording", "quality") = rec.quality;
    recording_bitrate: Int("recording", "bitrate") = rec.bitrate;
    recording_frame_rate: Int("recording", "frame_rate") = rec.frame_rate;
    recording_keyframe_interval: Int("recording", "keyframe_interval") = rec.keyframe_interval;
    recording_audio_codec: Text("recording", "audio_codec") = rec.audio_codec.name();
    recording_audio_bitrate: Int("recording", "audio_bitrate") = rec.audio_bitrate;
    recording_audio_vbr: Flag("recording", "audio_vbr") = rec.audio_vbr;
    recording_flac_compression: Int("recording", "flac_compression") = rec.flac_compression;
    clipboard_history: Flag("clipboard", "history") = c.clipboard.history;
    /// The Flatpak app ids given the clipboard in the background.
    clipboard_trusted: Set("clipboard", "trusted_apps") = c.clipboard.trusted_apps.clone();
    /// App ids a history pick pastes into with Ctrl+Shift+V.
    clipboard_terminal_apps: Set("clipboard", "terminal_apps") =
        c.clipboard.terminal_apps.clone();
    /// Programs whose password boxes take the keyboard after the user's input.
    focus_prompts: Set("focus", "prompts") = c.focus.prompts.clone();
    /// [`Settings::for_look`] leaves it at Classic, the compositor's default, so the key is written
    /// for either of the others.
    interface: Text("appearance", "interface") = Interface::Classic.name();
    /// A Classic scheme's name or a Blue variant's; empty for the interface's own.
    color_scheme: Text("appearance", "color_scheme") = c.color_scheme.clone().unwrap_or_default();
    /// A swatch's name or "#RRGGBB".
    glass_color: Text("glass", "color") =
        glass::swatch_name(c.glass.color).expect("the default glass colour is a swatch");
    mode: Text("appearance", "mode") = c.mode.mode.name();
    /// "19:00": the "hours" mode's local times.
    dark_from: Text("appearance", "dark_from") = hhmm(c.mode.from);
    dark_to: Text("appearance", "dark_to") = hhmm(c.mode.to);
    /// The Classic scheme worn while dark; empty for `CLASSIC_DARK_SCHEME`.
    dark_color_scheme: Text("appearance", "dark_color_scheme") =
        c.dark_color_scheme.clone().unwrap_or_default();
    glass_material: Text("glass", "material") = c.glass.material.name();
    glass_frame: Text("glass", "frame") = c.glass.frame.name();
    /// [`Settings::for_look`] leaves it at Glass, so "onyx" is written whenever it is picked.
    glass_style: Text("glass", "style") = glass::Style::default().name();
    glass_notification_style: Text("glass", "notification_style") = c.glass.notification.name();
    /// 0 to 100.
    glass_intensity: Int("glass", "intensity") = c.glass.intensity;
    glass_transparency: Flag("glass", "transparency") = c.glass.transparency;
    /// 1 to `glass::BLUR_MAX`.
    glass_blur: Int("glass", "blur") = c.glass.blur;
    glass_streaks: Flag("glass", "streaks") = c.glass.streaks;
    glass_fast_drag: Flag("glass", "fast_drag") = c.glass.fast_drag;
    glass_blur_frames: Flag("glass", "blur_frames") = c.glass.blur_frames;
    glass_opaque_max: Flag("glass", "opaque_when_maximized") = c.glass.opaque_when_maximized;
    /// 0 to 100.
    glass_orb_glow: Int("glass", "orb_glow") = c.glass.orb_glow;
    /// A picture's path or a `reprise:` built-in; empty for none.
    // The built-in as the file names it; the config holds its tinted variant.
    wallpaper: Text("wallpaper", "image") =
        reprisekit::interfaces::default_wallpaper(interface).map(|b| b.uri()).unwrap_or_default();
    wallpaper_position: Text("wallpaper", "position") = c.wallpaper.position.name();
    wallpaper_water: Text("wallpaper", "water") = c.wallpaper.water.name();
    drive_insert: Text("drives", "on_insert") = c.drives_on_insert.name();
    /// A folder; empty shows `wallpaper` alone.
    slideshow: Text("wallpaper", "slideshow") = String::new();
    /// Entry n is desktop n's own picture, spelled as `wallpaper` is; empty for `wallpaper`.
    wallpaper_desktops: Strings("wallpaper", "desktops") = Vec::<String>::new();
    /// Minutes per slideshow picture.
    slideshow_interval: Int("wallpaper", "interval") = c.wallpaper.interval;
    slideshow_shuffle: Flag("wallpaper", "shuffle") = c.wallpaper.shuffle;
    saver: Text("screensaver", "name") = c.screensaver.kind.name();
    saver_speed: Int("screensaver", "speed") = c.screensaver.options.speed;
    saver_stars: Int("screensaver", "stars") = c.screensaver.options.stars;
    saver_shapes: Int("screensaver", "shapes") = c.screensaver.options.shapes;
    saver_cycle: Flag("screensaver", "cycle_colors") = c.screensaver.options.cycle_colors;
    /// Empty is the Pictures folder.
    saver_folder: Text("screensaver", "folder") = String::new();
    saver_photo_seconds: Int("screensaver", "photo_seconds") = c.screensaver.options.photo_seconds;
    /// Empty for the interface's and its scheme's.
    background: Text("colors", "background") = String::new();
    /// The desktop's system icons, in order.
    system_icons: Names("", "system_icons") = c.system_icons.clone();
    /// The widgets standing on the desktop, by name.
    desktop_widgets: Set("", "desktop_widgets") =
        c.desktop_widgets.iter().map(|k| k.name().into()).collect::<Vec<String>>();
    taskbar_buttons: Text("taskbar", "buttons") = c.taskbar.buttons.name();
    taskbar_pinned: Flag("taskbar", "pinned") = c.taskbar.pinned;
    taskbar_small_icons: Flag("taskbar", "small_icons") = c.taskbar.small_icons;
    taskbar_show_desktop: Flag("taskbar", "show_desktop_button") = c.taskbar.show_desktop_button;
    taskbar_peek: Flag("taskbar", "peek") = c.taskbar.peek;
    taskbar_tray_overflow: Flag("taskbar", "tray_overflow") = c.taskbar.tray_overflow;
    taskbar_badges: Flag("taskbar", "badges") = c.taskbar.badges;
    taskbar_per_monitor: Flag("taskbar", "per_monitor_buttons") = c.taskbar.per_monitor_buttons;
    taskbar_all_displays: Flag("taskbar", "all_displays") = c.taskbar.all_displays;
    taskbar_network_meter: Flag("taskbar", "network_meter") = c.taskbar.network_meter;
    taskbar_calendar_events: Flag("taskbar", "calendar_events") = c.taskbar.calendar_events;
    notification_sound: Flag("notifications", "sound") = c.notifications.sound;
    /// Programs, by key, whose balloons or sounds are off.
    notify_no_balloons: Set("notifications", "no_balloons") =
        c.notifications.no_balloons.clone();
    notify_no_sounds: Set("notifications", "no_sounds") = c.notifications.no_sounds.clone();
    /// From and To as "HH:MM", empty for none.
    quiet_hours: Strings("notifications", "quiet_hours") =
        (c.notifications.quiet_hours).map(|(f, t)| vec![hhmm(f), hhmm(t)]).unwrap_or_default();
    auto_dnd: Flag("notifications", "auto_dnd") = c.notifications.auto_dnd;
    sound_theme: Text("sounds", "theme") = c.sounds.theme.clone();
    bell: Flag("sounds", "bell") = c.sounds.bell;
    sound_events: Flag("sounds", "events") = c.sounds.events;
    allow_boost: Flag("sounds", "allow_boost") = c.sounds.allow_boost;
    taskbar_position: Text("taskbar", "position") = c.taskbar.position.name();
    /// A left or right bar's width, 0 for the interface's own.
    taskbar_side_width: Int("taskbar", "side_width") = c.taskbar.side_width;
    taskbar_auto_hide: Flag("taskbar", "auto_hide") = c.taskbar.auto_hide;
    taskbar_reveal_on_edge: Flag("taskbar", "reveal_on_edge") = c.taskbar.reveal_on_edge;
    taskbar_reveal_on_keys: Flag("taskbar", "reveal_on_keys") = c.taskbar.reveal_on_keys;
    taskbar_reveal_on_attention: Flag("taskbar", "reveal_on_attention") =
        c.taskbar.reveal_on_attention;
    /// Seconds a button flashes, 0 to [`ATTENTION_FLASH_MAX`].
    taskbar_attention_flash: Int("taskbar", "attention_flash") = c.taskbar.attention_flash;
    recent_files: Flag("privacy", "recent_files") = c.recent_files;
    /// Off, every program asking for the location is refused without a prompt.
    location: Flag("privacy", "location") = c.location;
    /// The red border around what is shared.
    capture_border: Flag("privacy", "capture_border") = c.capture_border;
    debug_overlay: Flag("debug", "overlay") = c.debug.overlay;
    debug_overlay_in_captures: Flag("debug", "overlay_in_captures") = c.debug.overlay_in_captures;
    launcher_files: Flag("launcher", "search_files") = c.launcher_files;
    launcher_contents: Flag("launcher", "contents") = c.launcher_contents;
    launcher_windows: Flag("launcher", "windows") = c.launcher_windows;
    /// Search providers by desktop id, in order.
    launcher_providers: Strings("launcher", "providers") = c.launcher_providers.clone();
    launcher_providers_off: Set("launcher", "providers_off") = c.launcher_providers_off.clone();
    thumbnail_cache: Flag("thumbnail_cache", "enabled") = thumbs.enabled;
    /// In MiB.
    thumbnail_max_mb: Int("thumbnail_cache", "max_mb") = thumbs.max_mb;
    external_thumbnailers: Flag("thumbnail_cache", "external_thumbnailers") =
        thumbs.external_thumbnailers;
    /// 0 to [`repriseconf::LOW_SPACE_MAX`]; 0 turns the warning off.
    low_space_percent: Int("storage", "low_space_percent") = repriseconf::LOW_SPACE_PERCENT;
    remote_port: Int("remote_desktop", "port") = remote.port;
    remote_quality: Text("remote_desktop", "quality") = remote.quality.name();
    remote_frame_rate: Int("remote_desktop", "frame_rate") = remote.frame_rate;
    remote_encoder: Text("remote_desktop", "encoder") = remote.encoder.name();
    remote_sound: Flag("remote_desktop", "sound") = remote.sound;
    remote_lock_on_leave: Flag("remote_desktop", "lock_on_leave") = remote.lock_on_leave;
    remote_lock_grace_s: Int("remote_desktop", "lock_grace_s") = remote.lock_grace_s;
    remote_capture_border: Flag("remote_desktop", "capture_border") = remote.capture_border;
    remote_laptop_screen: Text("remote_desktop", "laptop_screen") = remote.laptop_screen.name();
    remote_second_client: Text("remote_desktop", "second_client") = remote.second_client.name();
    /// 1 to [`DESKTOPS_MAX`]; 1 turns virtual desktops off.
    desktops: Int("workspaces", "count") = c.workspaces as i64;
    /// Entry n names desktop n, empty for its number.
    desktop_names: Strings("workspaces", "names") = c.workspace_names.clone();
    desktop_animation: Text("workspaces", "animation") = c.workspace_animation.style.name();
    desktop_animation_ms: Int("workspaces", "animation_ms") = c.workspace_animation.ms;
    /// Only the Glass taskbar reads it.
    pager_mark: Text("workspaces", "pager") = c.pager_mark.name();
    wheel_on_desktop: Flag("workspaces", "wheel_on_desktop") = c.wheel_on_desktop;
    remember_windows: Flag("windows", "remember") = c.remember_windows;
    window_tabs: Flag("windows", "tabs") = c.window_tabs;
    /// "auto" reads as the interface's default.
    window_shake: Flag("windows", "shake") = c.window_shake;
    title_double_click: Text("windows", "title_double_click") = c.title_double_click.name();
    /// Percent, 0 off.
    dim_inactive: Int("windows", "dim_inactive") = c.dim_inactive;
    /// Frames a second, 0 the refresh rate.
    hidden_frame_rate: Int("windows", "hidden_frame_rate") = c.hidden_frame_rate;
    session_restore: Flag("session", "restore") = c.session.restore;
    /// App ids never started again, globs allowed.
    session_exclude: Set("session", "exclude") = c.session.exclude.clone();
    session_end_processes: Flag("session", "end_processes") = c.session.end_processes;
    restart_notice: Flag("updates", "restart_notice") = c.restart_notice;
    shm_gpu_copy: Flag("display", "shm_gpu_copy") = c.shm_gpu_copy;
    xwayland_native_scale: Flag("display", "xwayland_native_scale") = c.xwayland_native_scale;
    font_family: List("fonts", "family") = fonts.family.join(", ");
    font_size_px: Int("fonts", "size_px") = fonts.size_px;
    font_antialias: Flag("fonts", "antialias") = fonts.antialias;
    font_subpixel: Text("fonts", "subpixel") = c.subpixel.name();
    font_contrast: Text("fonts", "contrast") = c.text_contrast.name();
    /// The second dialog font; empty for none.
    font_shell_dlg: Text("fonts", "shell_dlg") = fonts.shell_dlg.clone().unwrap_or_default();
    icon_theme: Text("icons", "theme") = c.icons.theme.clone();
    /// "auto" or a GTK theme's name.
    gtk_theme: Text("toolkits", "gtk_theme") = c.toolkits.gtk_theme.clone();
    /// "auto" or a Qt platform theme.
    qt_platform_theme: Text("toolkits", "qt_platform_theme") = c.toolkits.qt_platform_theme.clone();
    font_smoothing: Text("toolkits", "font_smoothing") = c.toolkits.font_smoothing.name();
    /// GTK4 and libadwaita programs take the look's colours.
    gtk4_colors: Flag("toolkits", "gtk4_colors") = c.toolkits.gtk4_colors;
    /// Empty keeps the session's theme.
    cursor_theme: Text("cursor", "theme") = c.cursor.theme.clone();
    /// In pixels; 0 keeps the session's size.
    cursor_size: Int("cursor", "size") = c.cursor.size;
    frame_width: Int("metrics", "frame_width") = m.frame_width;
    caption_height: Int("metrics", "caption_height") = m.caption_height;
    taskbar_height: Int("metrics", "taskbar_height") = m.taskbar_height;
    menu_shadow: Int("metrics", "menu_shadow") = m.menu_shadow;
    menu_hover_ms: Int("metrics", "menu_hover_ms") = m.menu_hover_ms;
    menu_fade_ms: Int("metrics", "menu_fade_ms") = m.menu_fade_ms;
    menu_animation: Text("effects", "menu_animation") = fx.menu_animation.name();
    window_animation: Flag("effects", "window_animation") = fx.window_animation;
    window_open_ms: Int("effects", "window_open_ms") = fx.window_open_ms;
    window_close_ms: Int("effects", "window_close_ms") = fx.window_close_ms;
    hover_fade: Flag("effects", "hover_fade") = fx.hover_fade;
    hover_in_ms: Int("effects", "hover_in_ms") = fx.hover_in_ms;
    hover_out_ms: Int("effects", "hover_out_ms") = fx.hover_out_ms;
    taskbar_slide: Flag("effects", "taskbar_slide") = fx.taskbar_slide;
    session_fade: Flag("effects", "session_fade") = fx.session_fade;
    logon_animation: Flag("effects", "logon_animation") = fx.logon_animation;
    peek_fade: Flag("effects", "peek_fade") = fx.peek_fade;
    tooltip_fade: Flag("effects", "tooltip_fade") = fx.tooltip_fade;
    preview_fade: Flag("effects", "preview_fade") = fx.preview_fade;
    switcher_fade: Flag("effects", "switcher_fade") = fx.switcher_fade;
    switcher_glide: Flag("effects", "switcher_glide") = fx.switcher_glide;
    minimize_animation: Flag("effects", "minimize_animation") = fx.minimize_animation;
    task_button_slide: Flag("effects", "task_button_slide") = fx.task_button_slide;
    reduce_motion: Flag("effects", "reduce_motion") = fx.reduce_motion;
    double_click_ms: Int("metrics", "double_click_ms") = m.double_click_ms;
    kb_layout: Text("keyboard", "layout") = c.keyboard.layout.clone();
    kb_variant: Text("keyboard", "variant") = c.keyboard.variant.clone();
    kb_model: Text("keyboard", "model") = c.keyboard.model.clone();
    kb_options: Text("keyboard", "options") = c.keyboard.options.clone();
    repeat_rate: Int("keyboard", "repeat_rate") = c.keyboard.repeat_rate;
    repeat_delay: Int("keyboard", "repeat_delay") = c.keyboard.repeat_delay;
    layout_per_window: Flag("keyboard", "layout_per_window") = c.keyboard.layout_per_window;
    num_lock: Flag("keyboard", "num_lock") = c.keyboard.num_lock;
    shortcut_overlay: Flag("shortcut_overlay", "enabled") = c.shortcut_overlay.enabled;
    shortcut_overlay_ms: Int("shortcut_overlay", "delay_ms") = c.shortcut_overlay.delay_ms;
    standby: Text("power", "standby") = c.power.standby.clone();
    poweroff: Text("power", "poweroff") = c.power.poweroff.clone();
    reboot: Text("power", "reboot") = c.power.reboot.clone();
    hibernate: Text("power", "hibernate") = c.power.hibernate.clone();
    lock_on_sleep: Flag("power", "lock_on_sleep") = c.power.lock_on_sleep;
    lock_after: Int("idle", "lock_after") = c.idle.lock_after;
    /// An address or object path; empty is off.
    away_device: Text("lock", "away_device") = c.lock.away_device.clone();
    away_after_s: Int("lock", "away_after_s") = c.lock.away_after_s;
    lock_media: Text("lock", "media") = c.lock.media.name();
    blank_after: Int("idle", "blank_after") = c.idle.blank_after;
    lock_fade: Int("idle", "lock_fade") = c.idle.lock_fade;
    /// libinput's -1..1 speed in tenths, so the trackbar's steps and `Eq` both work.
    mouse_speed: Tenths("mouse", "speed", (-10, 10)) = tenths(c.mouse.speed);
    mouse_accel: Flag("mouse", "acceleration") = c.mouse.acceleration;
    mouse_natural: Flag("mouse", "natural_scroll") = c.mouse.natural_scroll;
    /// In tenths, like the pointer speeds.
    mouse_scroll_speed: Tenths("mouse", "scroll_speed", (1, 100)) = tenths(c.mouse.scroll_speed);
    mouse_middle: Flag("mouse", "middle_emulation") = c.mouse.middle_emulation;
    mouse_left_handed: Flag("mouse", "left_handed") = c.mouse.left_handed;
    touchpad_speed: Tenths("touchpad", "speed", (-10, 10)) = tenths(c.touchpad.pointer.speed);
    touchpad_accel: Flag("touchpad", "acceleration") = c.touchpad.pointer.acceleration;
    touchpad_natural: Flag("touchpad", "natural_scroll") = c.touchpad.pointer.natural_scroll;
    touchpad_left_handed: Flag("touchpad", "left_handed") = c.touchpad.pointer.left_handed;
    touchpad_scroll_speed: Tenths("touchpad", "scroll_speed", (1, 100)) =
        tenths(c.touchpad.pointer.scroll_speed);
    touchpad_enabled: Flag("touchpad", "enabled") = c.touchpad.enabled;
    disable_with_mouse: Flag("touchpad", "disable_with_mouse") = c.touchpad.disable_with_mouse;
    click_method: Text("touchpad", "click_method") = c.touchpad.click_method.name();
    tap_to_click: Flag("touchpad", "tap_to_click") = c.touchpad.tap_to_click;
    two_finger_scroll: Flag("touchpad", "two_finger_scroll") = c.touchpad.two_finger_scroll;
    two_finger_tap_right_click: Flag("touchpad", "two_finger_tap_right_click") =
        c.touchpad.two_finger_tap_right_click;
    disable_while_typing: Flag("touchpad", "disable_while_typing") =
        c.touchpad.disable_while_typing;
    gestures_enabled: Flag("gestures", "enabled") = c.gestures.enabled;
    gesture_fingers: Int("gestures", "fingers") = c.gestures.fingers;
    snap_enabled: Flag("window_snapping", "enabled") = c.window_snapping.enabled;
    /// The snap layouts on a resting maximize button.
    snap_picker: Flag("window_snapping", "picker") = c.window_snapping.picker;
    /// The snap layouts in a bar at the top while a title bar is dragged toward it.
    snap_bar: Flag("window_snapping", "bar") = c.window_snapping.bar;
    /// The specs apart by spaces or commas, empty for the built-in six.
    snap_layouts: Words("window_snapping", "layouts") = String::new();
    /// Px from a screen edge where a drag snaps.
    snap_distance: Int("window_snapping", "distance") = c.window_snapping.distance;
    nl_enabled: Flag("night_light", "enabled") = c.night_light.enabled;
    /// Kelvin at night.
    nl_temperature: Int("night_light", "temperature") = c.night_light.temperature;
    nl_schedule: Text("night_light", "schedule") = c.night_light.schedule.name();
    /// "21:00": the fixed schedule's local times.
    nl_from: Text("night_light", "from") = hhmm(c.night_light.from);
    nl_to: Text("night_light", "to") = hhmm(c.night_light.to);
    sticky_keys: Flag("accessibility", "sticky_keys") = a.sticky_keys;
    sticky_lock: Flag("accessibility", "sticky_lock") = a.sticky_lock;
    sticky_two_keys_off: Flag("accessibility", "sticky_two_keys_off") = a.sticky_two_keys_off;
    slow_keys: Flag("accessibility", "slow_keys") = a.slow_keys;
    /// Tenths of a second, 3 to 20.
    slow_keys_delay: Tenths("accessibility", "slow_keys_delay", (3, 20)) = a.slow_keys_delay / 100;
    bounce_keys: Flag("accessibility", "bounce_keys") = a.bounce_keys;
    /// Tenths of a second, 1 to 20.
    bounce_keys_delay: Tenths("accessibility", "bounce_keys_delay", (1, 20)) =
        a.bounce_keys_delay / 100;
    key_shortcuts: Flag("accessibility", "shortcuts") = a.shortcuts;
    high_contrast_shortcut: Flag("accessibility", "high_contrast_shortcut") =
        a.high_contrast_shortcut;
    color_filter: Text("accessibility", "color_filter") = a.color_filter.name();
    /// Percent, 0 to 100.
    color_filter_intensity: Int("accessibility", "color_filter_intensity") =
        a.color_filter_intensity;
    magnifier_follow: Text("accessibility", "magnifier_follow") = a.magnifier_follow.name();
    mouse_keys: Flag("accessibility", "mouse_keys") = a.mouse_keys;
    mouse_keys_num_lock: Flag("accessibility", "mouse_keys_num_lock") = a.mouse_keys_num_lock;
    /// Pixels a second.
    mouse_keys_speed: Int("accessibility", "mouse_keys_speed") = a.mouse_keys_speed;
    /// Tenths of a second, 0 to 50.
    mouse_keys_acceleration: Tenths("accessibility", "mouse_keys_acceleration", (0, 50)) =
        a.mouse_keys_acceleration / 100;
    /// Percent.
    text_size: Int("accessibility", "text_size") = a.text_size;
    visual_bell: Text("accessibility", "visual_bell") = a.visual_bell.name();
    locate_pointer: Flag("accessibility", "locate_pointer") = a.locate_pointer;
}
