//! The `config.toml` schema as serde reads it, before validation.

use super::{
    AccessibilityConfig, BluetoothConfig, ClipboardConfig, CursorConfig, DebugConfig, FocusConfig,
    FoldersConfig, GesturesConfig, IconsConfig, IdleConfig, KeyboardConfig, LockConfig,
    NIGHT_KELVIN, NightLightConfig, NightSchedule, NotificationsConfig, OsdConfig, PowerConfig,
    PreviewsConfig, ScreenshotConfig, SessionConfig, ShortcutOverlay, SoundsConfig, TabletConfig,
    ToolkitsConfig, TouchscreenConfig, parse_hhmm,
};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileFonts {
    pub family: Option<Vec<String>>,
    pub size_px: Option<u32>,
    pub antialias: Option<bool>,
    pub subpixel: Option<String>,
    pub contrast: Option<String>,
    pub shell_dlg: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileKeybind {
    pub keys: String,
    pub action: String,
    pub command: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileGlobalShortcut {
    pub app: String,
    pub id: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub keys: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileQuickLaunch {
    pub label: String,
    pub icon: Option<String>,
    pub command: Option<String>,
    pub action: Option<String>,
}

#[derive(Deserialize, Default, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FileMenuEntry {
    pub label: Option<String>,
    pub icon: Option<String>,
    pub command: Option<String>,
    pub action: Option<String>,
    pub separator: Option<bool>,
    pub submenu: Option<String>,
    pub items: Option<Vec<FileMenuEntry>>,
    pub tip: Option<String>,
    /// A default row's id, which `[[startmenu_changes]]` names it by; None for the file's rows.
    #[serde(skip)]
    pub id: Option<String>,
    /// The Settings pages a `submenu = "settings"` row from `[[startmenu_changes]]` lists among
    /// what it fills; None for a `[[startmenu]]` row, which hides none.
    #[serde(skip)]
    pub fixed: Option<Vec<FileMenuEntry>>,
}

/// One `[[startmenu_changes]]` entry: with `default`, a change to that default row; without, a
/// row of the user's own, written as a `[[startmenu]]` entry. config.example.toml has the rules.
#[derive(Deserialize, Default, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FileMenuChange {
    pub default: Option<String>,
    pub hidden: Option<bool>,
    pub folder: Option<String>,
    pub after: Option<String>,
    pub label: Option<String>,
    pub icon: Option<String>,
    pub command: Option<String>,
    pub action: Option<String>,
    pub separator: Option<bool>,
    pub submenu: Option<String>,
    pub items: Option<Vec<FileMenuEntry>>,
    pub tip: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileMouse {
    pub speed: Option<f64>,
    pub acceleration: Option<bool>,
    pub natural_scroll: Option<bool>,
    pub scroll_speed: Option<f64>,
    pub middle_emulation: Option<bool>,
    pub left_handed: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileTouchpad {
    pub speed: Option<f64>,
    pub acceleration: Option<bool>,
    pub natural_scroll: Option<bool>,
    pub scroll_speed: Option<f64>,
    pub middle_emulation: Option<bool>,
    pub left_handed: Option<bool>,
    pub enabled: Option<bool>,
    pub disable_with_mouse: Option<bool>,
    pub click_method: Option<String>,
    pub tap_to_click: Option<bool>,
    pub two_finger_scroll: Option<bool>,
    pub two_finger_tap_right_click: Option<bool>,
    pub disable_while_typing: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileOutput {
    pub name: String,
    pub scale: Option<f64>,
    pub mode: Option<String>,
    pub adaptive_sync: Option<AutoFlag>,
    pub transform: Option<String>,
    /// An output's snap grid, read only to be ignored.
    #[allow(dead_code)]
    pub window_snapping: Option<serde::de::IgnoredAny>,
    pub position: Option<[i64; 2]>,
    pub primary: Option<bool>,
    pub icc_profile: Option<String>,
    pub wallpaper: Option<String>,
    pub wallpaper_position: Option<String>,
    /// Retired; read only to name it in [`Config::warn_retired`].
    pub color_profile: Option<serde::de::IgnoredAny>,
    pub hdr: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileSnapping {
    pub enabled: Option<bool>,
    pub picker: Option<bool>,
    pub bar: Option<bool>,
    pub layouts: Option<Vec<String>>,
    pub distance: Option<i64>,
    /// The snap grid's keys, read only to be ignored: the grid is gone.
    #[allow(dead_code)]
    pub threshold: Option<serde::de::IgnoredAny>,
    #[allow(dead_code)]
    pub columns: Option<serde::de::IgnoredAny>,
    #[allow(dead_code)]
    pub rows: Option<serde::de::IgnoredAny>,
    #[allow(dead_code)]
    pub column_weights: Option<serde::de::IgnoredAny>,
    #[allow(dead_code)]
    pub row_weights: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileDisplay {
    pub gpu: Option<String>,
    pub all_gpus: Option<bool>,
    pub auto_rotate: Option<bool>,
    pub overlay_planes: Option<bool>,
    pub shm_gpu_copy: Option<bool>,
    pub xwayland_native_scale: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileOverview {
    pub hot_corner: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileSwitcher {
    pub style: Option<String>,
    pub size: Option<String>,
    pub preview: Option<bool>,
    pub desktop: Option<bool>,
    pub peek: Option<bool>,
    pub flip: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FilePrivacy {
    pub recent_files: Option<bool>,
    pub location: Option<bool>,
    pub capture_border: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileDrives {
    pub on_insert: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileStorage {
    pub low_space_percent: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileUpdates {
    pub restart_notice: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileTimeZone {
    pub automatic: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileLauncher {
    pub search_files: Option<bool>,
    pub contents: Option<bool>,
    pub windows: Option<bool>,
    pub providers: Option<Vec<String>>,
    pub providers_off: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileWorkspaces {
    pub count: Option<i64>,
    pub animation: Option<String>,
    pub animation_ms: Option<i64>,
    pub pager: Option<String>,
    pub wheel_on_desktop: Option<bool>,
    pub names: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileEffects {
    pub window_animation: Option<bool>,
    pub window_open_ms: Option<i64>,
    pub window_close_ms: Option<i64>,
    pub window_scale: Option<f64>,
    pub hover_fade: Option<bool>,
    pub hover_in_ms: Option<i64>,
    pub hover_out_ms: Option<i64>,
    pub taskbar_slide: Option<bool>,
    pub taskbar_hide_ms: Option<i64>,
    pub task_button_slide: Option<bool>,
    pub menu_animation: Option<String>,
    pub session_fade: Option<bool>,
    pub session_fade_in_ms: Option<i64>,
    pub session_fade_out_ms: Option<i64>,
    pub logon_animation: Option<bool>,
    pub peek_fade: Option<bool>,
    pub tooltip_fade: Option<bool>,
    pub preview_fade: Option<bool>,
    pub switcher_fade: Option<bool>,
    pub switcher_glide: Option<bool>,
    pub minimize_animation: Option<bool>,
    pub reduce_motion: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileWindows {
    pub remember: Option<bool>,
    pub tabs: Option<bool>,
    pub shake: Option<AutoFlag>,
    pub title_double_click: Option<String>,
    pub dim_inactive: Option<i64>,
    pub hidden_frame_rate: Option<i64>,
}

/// A key that takes true, false or a word: "auto" (the interface's default), or "fullscreen" for
/// `adaptive_sync`.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum AutoFlag {
    Flag(bool),
    Word(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileWindowRule {
    pub app_id: String,
    pub title: Option<String>,
    pub size: Option<[i64; 2]>,
    pub position: Option<[i64; 2]>,
    pub output: Option<String>,
    pub state: Option<String>,
    pub desktop: Option<i64>,
    pub always_on_top: Option<bool>,
    pub sticky: Option<bool>,
    pub tab_group: Option<String>,
    pub from_menu: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileNightLight {
    pub enabled: Option<bool>,
    pub temperature: Option<i64>,
    pub schedule: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
}

impl FileNightLight {
    pub(super) fn apply(self, cfg: &mut NightLightConfig) -> Result<(), String> {
        if let Some(v) = self.enabled {
            cfg.enabled = v;
        }
        if let Some(t) = self.temperature {
            let (lo, hi) = (*NIGHT_KELVIN.start(), *NIGHT_KELVIN.end());
            if !(lo as i64..=hi as i64).contains(&t) {
                return Err(format!(
                    "night_light.temperature must be between {lo} and {hi}, got {t}"
                ));
            }
            cfg.temperature = t as u32;
        }
        if let Some(s) = self.schedule {
            cfg.schedule = NightSchedule::named(&s)
                .ok_or_else(|| format!("night_light.schedule {s:?} is not \"sun\" or \"fixed\""))?;
        }
        for (key, text, slot) in [("from", self.from, &mut cfg.from), ("to", self.to, &mut cfg.to)]
        {
            if let Some(t) = text {
                *slot = parse_hhmm(&t).ok_or_else(|| {
                    format!("night_light.{key} {t:?} is not a time like \"21:00\"")
                })?;
            }
        }
        if cfg.from == cfg.to {
            return Err("night_light.from and night_light.to must differ".into());
        }
        match (self.latitude, self.longitude) {
            (None, None) => {}
            (Some(lat), Some(lon)) => {
                if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                    return Err(format!(
                        "night_light: latitude must be within -90..90 and longitude \
                         within -180..180, got {lat}, {lon}"
                    ));
                }
                cfg.location = Some((lat, lon));
            }
            _ => return Err("night_light: latitude and longitude go together".into()),
        }
        Ok(())
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileAppearance {
    pub interface: Option<String>,
    pub color_scheme: Option<String>,
    pub mode: Option<String>,
    pub dark_from: Option<String>,
    pub dark_to: Option<String>,
    pub dark_color_scheme: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileGlass {
    pub color: Option<String>,
    pub intensity: Option<u8>,
    pub transparency: Option<bool>,
    pub blur: Option<u8>,
    pub streaks: Option<bool>,
    pub fast_drag: Option<bool>,
    pub blur_frames: Option<bool>,
    pub blur_rate: Option<u16>,
    pub orb_glow: Option<u8>,
    pub transmission: Option<[u8; 3]>,
    pub inactive_lift: Option<u8>,
    pub mode: Option<String>,
    pub dark_from: Option<String>,
    pub dark_to: Option<String>,
    pub material: Option<String>,
    pub frame: Option<String>,
    pub notification_style: Option<String>,
    pub style: Option<String>,
    pub opaque_when_maximized: Option<bool>,
    pub onyx_menu: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileTaskbar {
    pub position: Option<String>,
    pub buttons: Option<String>,
    pub pinned: Option<bool>,
    pub small_icons: Option<bool>,
    pub show_desktop_button: Option<bool>,
    pub peek: Option<bool>,
    pub tray_overflow: Option<bool>,
    pub badges: Option<bool>,
    pub per_monitor_buttons: Option<bool>,
    pub all_displays: Option<bool>,
    pub network_meter: Option<bool>,
    pub calendar_events: Option<bool>,
    pub auto_hide: Option<bool>,
    pub reveal_on_edge: Option<bool>,
    pub reveal_on_keys: Option<bool>,
    pub reveal_on_attention: Option<bool>,
    pub attention_flash: Option<i64>,
    pub side_width: Option<i64>,
    pub rows: Option<i64>,
    pub icons_off: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileWallpaper {
    pub image: Option<String>,
    pub position: Option<String>,
    /// Retired: the lock screen's backdrop follows the interface. Read only to be ignored.
    #[allow(dead_code)]
    pub lock_screen: Option<serde::de::IgnoredAny>,
    pub slideshow: Option<String>,
    pub interval: Option<i64>,
    pub shuffle: Option<bool>,
    pub water: Option<String>,
    pub water_rate: Option<toml::Value>,
    pub desktops: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct FileScreensaver {
    pub name: Option<String>,
    pub speed: Option<i64>,
    pub stars: Option<i64>,
    pub shapes: Option<i64>,
    pub cycle_colors: Option<bool>,
    pub folder: Option<String>,
    pub photo_seconds: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct FileConfig {
    pub terminal: Option<String>,
    pub script_terminal: Option<String>,
    pub script_open: Option<String>,
    pub confirm_scripts: Option<bool>,
    pub task_manager: Option<String>,
    /// Retired, as `FileOutput::hdr`.
    pub renderer: Option<serde::de::IgnoredAny>,
    pub colors: Option<HashMap<String, String>>,
    pub metrics: Option<HashMap<String, i32>>,
    pub fonts: Option<FileFonts>,
    pub keybinds: Option<Vec<FileKeybind>>,
    pub global_shortcuts: Option<Vec<FileGlobalShortcut>>,
    /// `[portal]` is read by reprise-portal; accepted here so the file parses.
    #[allow(dead_code)]
    pub portal: Option<serde::de::IgnoredAny>,
    pub remote_desktop: crate::remote::RemoteDesktop,
    pub recording: crate::recording::Recording,
    /// `[recycle_bin]` is read by `reprisefs::bincap::Policy`; accepted here so the file parses.
    #[allow(dead_code)]
    pub recycle_bin: Option<serde::de::IgnoredAny>,
    pub drives: Option<FileDrives>,
    pub bluetooth: BluetoothConfig,
    pub storage: Option<FileStorage>,
    pub thumbnail_cache: crate::ThumbnailCache,
    pub startmenu: Option<Vec<FileMenuEntry>>,
    pub startmenu_changes: Option<Vec<FileMenuChange>>,
    pub quicklaunch: Option<Vec<FileQuickLaunch>>,
    pub startmenu_banner: Option<String>,
    pub startmenu_style: Option<String>,
    pub startmenu_places: Option<Vec<String>>,
    pub startmenu_power: Option<String>,
    pub startmenu_programs: Option<u32>,
    pub keyboard: KeyboardConfig,
    pub mouse: Option<FileMouse>,
    pub touchpad: Option<FileTouchpad>,
    pub touchscreen: TouchscreenConfig,
    pub tablets: Vec<TabletConfig>,
    pub idle: IdleConfig,
    pub power: PowerConfig,
    pub desktop_icons: Option<bool>,
    /// Retired: `[folders] hide_extensions` sets the desktop's labels too.
    #[allow(dead_code)]
    pub desktop_extensions: Option<serde::de::IgnoredAny>,
    pub folders: FoldersConfig,
    pub start_icon: Option<bool>,
    pub system_icons: Option<Vec<String>>,
    pub desktop_widgets: Option<Vec<String>>,
    pub wallpaper: Option<FileWallpaper>,
    pub screensaver: Option<FileScreensaver>,
    pub display: Option<FileDisplay>,
    pub outputs: Option<Vec<FileOutput>>,
    pub adaptive_sync: Option<AutoFlag>,
    pub window_snapping: Option<FileSnapping>,
    pub screenshot: ScreenshotConfig,
    pub previews: PreviewsConfig,
    pub osd: OsdConfig,
    pub lock: LockConfig,
    pub switcher: Option<FileSwitcher>,
    pub overview: Option<FileOverview>,
    pub gestures: GesturesConfig,
    pub clipboard: ClipboardConfig,
    pub focus: FocusConfig,
    pub notifications: NotificationsConfig,
    pub sounds: SoundsConfig,
    pub privacy: Option<FilePrivacy>,
    pub updates: Option<FileUpdates>,
    pub time_zone: Option<FileTimeZone>,
    pub debug: DebugConfig,
    pub launcher: Option<FileLauncher>,
    pub shortcut_overlay: ShortcutOverlay,
    pub night_light: Option<FileNightLight>,
    pub workspaces: Option<FileWorkspaces>,
    pub effects: Option<FileEffects>,
    pub accessibility: AccessibilityConfig,
    pub windows: Option<FileWindows>,
    pub session: SessionConfig,
    pub window_rules: Option<Vec<FileWindowRule>>,
    /// Deserialized by the compositor, whose types the pads' bindings are.
    pub tablet_pads: Option<Vec<toml::Value>>,
    pub icons: IconsConfig,
    pub cursor: CursorConfig,
    pub toolkits: ToolkitsConfig,
    pub appearance: Option<FileAppearance>,
    pub glass: Option<FileGlass>,
    pub taskbar: Option<FileTaskbar>,
}
