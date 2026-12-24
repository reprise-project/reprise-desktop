//! `config.toml`: parsing, validation and defaults for every section, read by the compositor and
//! by reprise-settings alike. The compositor adds the parts built from its own types (binds, menus,
//! window rules, tablet pads) on top.

mod accessibility;
mod appearance;
mod desktop;
mod effects;
pub mod file;
mod input;
mod output;
mod parse;
mod power;
mod startmenu;

#[cfg(test)]
mod tests;

pub use accessibility::*;
pub use appearance::*;
pub use desktop::*;
pub use effects::*;
pub use input::*;
pub use output::*;
pub use parse::{Dropped, DroppedKey, METRIC_MAX, lenient, lenient_over};
pub use power::*;
use reprisekit::interface::Interface;
use reprisekit::theme::Theme;
pub use startmenu::*;

/// `config.toml` validated, every key the file leaves out at its default.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub terminal: String,
    pub script_terminal: reprisefs::program::ScriptEnd,
    pub script_open: reprisefs::program::ScriptOpen,
    pub confirm_scripts: bool,
    pub task_manager: Option<String>,
    /// Retired keys (`renderer`, `outputs.<name>.hdr`, `.color_profile`), kept so
    /// an older file loads; [`Config::warn_retired`] names them.
    pub retired: Vec<String>,
    /// Includes `[accessibility] text_size`.
    pub theme: Theme,
    pub startmenu_banner: String,
    pub startmenu_style: StartMenuStyle,
    /// The places the Glass and Blue Start menus' right column shows, besides the home folder,
    /// Recent Items and Help and Support.
    pub startmenu_places: Vec<StartPlace>,
    pub startmenu_power: reprisekit::startpanel::PowerButton,
    /// How many frequent programs the Glass and Blue Start menus list, 0 to
    /// [`STARTMENU_PROGRAMS_MAX`].
    pub startmenu_programs: u32,
    pub keyboard: KeyboardConfig,
    pub mouse: PointerConfig,
    pub touchpad: TouchpadConfig,
    pub touchscreen: TouchscreenConfig,
    pub tablets: Vec<TabletConfig>,
    pub idle: IdleConfig,
    pub idle_battery: IdleOverrides,
    pub power: PowerConfig,
    pub lock: LockConfig,
    pub desktop_icons: bool,
    pub folders: FoldersConfig,
    pub start_icon: bool,
    /// The desktop's system icons, in order: `documents`, `computer`, `home`,
    /// `recycle-bin`. Old `my-documents`/`my-computer` read as the new names.
    pub system_icons: Vec<String>,
    /// The widgets standing on the desktop, each once, in the order listed.
    pub desktop_widgets: Vec<reprisekit::controls::deskwidget::Kind>,
    pub wallpaper: WallpaperConfig,
    pub screensaver: ScreensaverConfig,
    /// `[display] gpu`: the DRM device whose connectors are driven, read once at startup.
    pub gpu: Option<std::path::PathBuf>,
    /// `[display] all_gpus`: open every GPU of the seat, not only the one that draws; read once
    /// at startup.
    pub all_gpus: bool,
    /// `[display] auto_rotate`: the built-in screen turns with the machine while an accelerometer
    /// reports which way up it is held; off is the rotation lock.
    pub auto_rotate: bool,
    /// `[display] overlay_planes`: an opaque client buffer may go to an overlay plane instead of
    /// being drawn into the frame, except while a window is dragged or resized.
    pub overlay_planes: bool,
    /// `[display] shm_gpu_copy`: on an Intel integrated GPU with `/dev/udmabuf` access, a
    /// shared-memory window's pixels are copied into its texture by the GPU instead of the CPU.
    pub shm_gpu_copy: bool,
    /// `[display] xwayland_native_scale`: X11 programs draw at the largest output's whole scale
    /// instead of scale 1, and are told it through `Xft.dpi`.
    pub xwayland_native_scale: bool,
    pub outputs: Vec<OutputConfig>,
    pub adaptive_sync: VrrPolicy,
    pub window_snapping: SnapConfig,
    pub screenshot: ScreenshotConfig,
    pub previews: PreviewsConfig,
    pub osd: OsdConfig,
    pub switcher: SwitcherConfig,
    pub hot_corner: HotCorner,
    pub gestures: GesturesConfig,
    pub clipboard: ClipboardConfig,
    pub focus: FocusConfig,
    pub notifications: NotificationsConfig,
    pub sounds: SoundsConfig,
    pub recent_files: bool,
    pub location: bool,
    pub capture_border: bool,
    /// `[remote_desktop]`: reprise-rdp's settings; the compositor reads its `capture_border`.
    pub remote_desktop: crate::remote::RemoteDesktop,
    /// `[recording]`: reprise-record's settings.
    pub recording: crate::recording::Recording,
    /// `[updates] restart_notice`: Software Updates says when the running system needs a restart.
    pub restart_notice: bool,
    /// `[drives] on_insert`: what reprise-drives does with a plugged-in drive.
    pub drives_on_insert: String,
    /// `[storage] low_space_percent`, clamped to 0..=[`crate::LOW_SPACE_MAX`].
    pub low_space_percent: u8,
    pub bluetooth: BluetoothConfig,
    pub thumbnail_cache: crate::ThumbnailCache,
    /// `[time_zone] automatic`: the compositor sets the time zone from the location.
    pub auto_time_zone: bool,
    pub debug: DebugConfig,
    pub shortcut_overlay: ShortcutOverlay,
    pub launcher_files: bool,
    /// `[launcher] contents`: file search also asks localsearch for files by their contents.
    pub launcher_contents: bool,
    /// `[launcher] windows`: the launcher finds open windows.
    pub launcher_windows: bool,
    /// `[launcher] providers`: programs' search providers by desktop id, in the order their
    /// sections show ([`reprisefs::searchproviders::arrange`]).
    pub launcher_providers: Vec<String>,
    /// `[launcher] providers_off`: the providers never asked.
    pub launcher_providers_off: Vec<String>,
    pub night_light: NightLightConfig,
    pub workspaces: usize,
    /// `[workspaces] names`: entry n names desktop n; see [`desktop_name`].
    pub workspace_names: Vec<String>,
    pub workspace_animation: SwitchAnimation,
    pub pager_mark: reprisekit::taskbar::PagerMark,
    /// `[workspaces] wheel_on_desktop`: the wheel over the desktop steps desktops as over the pager.
    pub wheel_on_desktop: bool,
    pub effects: EffectsConfig,
    pub accessibility: AccessibilityConfig,
    pub remember_windows: bool,
    pub window_tabs: bool,
    /// `[windows] shake`, resolved against the interface.
    pub window_shake: bool,
    pub title_double_click: TitleDoubleClick,
    /// `[windows] dim_inactive`: how much darker, in percent, a window without the focus draws.
    pub dim_inactive: u8,
    /// `[windows] hidden_frame_rate`: frames a second at most for a fifo or timed commit no
    /// output shows; 0 is the refresh rate.
    pub hidden_frame_rate: u32,
    pub session: SessionConfig,
    pub icons: IconsConfig,
    pub cursor: CursorConfig,
    pub toolkits: ToolkitsConfig,
    /// `[fonts] subpixel`.
    pub subpixel: reprisekit::raster::Subpixel,
    /// `[fonts] contrast`.
    pub text_contrast: reprisekit::text::Contrast,
    pub interface: Interface,
    pub color_scheme: Option<String>,
    pub blue_variant: reprisekit::blue::Variant,
    /// `glass.mode` follows `dark`.
    pub glass: reprisekit::glass::Settings,
    /// `[appearance] mode`, `dark_from` and `dark_to`.
    pub mode: ModeConfig,
    /// Whether the look in force is dark: `mode` "dark", or under a schedule the compositor's
    /// pick (`darkmode`). Every interface's theme is built for it.
    pub dark: bool,
    /// `[appearance] dark_color_scheme`: the Classic scheme worn while dark, else
    /// [`CLASSIC_DARK_SCHEME`]; a High Contrast `color_scheme` sets it aside.
    pub dark_color_scheme: Option<String>,
    /// The `[glass]` keys read in `[appearance]`'s stead (`glass.mode`, `glass.dark_from`,
    /// `glass.dark_to`), for the config notice.
    pub moved: Vec<String>,
    pub taskbar: TaskbarConfig,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            terminal: reprisefs::apps::DEFAULT_TERMINAL.into(),
            script_terminal: reprisefs::program::ScriptEnd::Stay,
            script_open: reprisefs::program::ScriptOpen::Run,
            confirm_scripts: true,
            task_manager: None,
            retired: Vec::new(),
            theme: Theme::default(),
            startmenu_banner: "Reprise Desktop".into(),
            startmenu_style: StartMenuStyle::Classic,
            startmenu_places: StartPlace::ALL.to_vec(),
            startmenu_power: reprisekit::startpanel::PowerButton::ShutDown,
            startmenu_programs: STARTMENU_PROGRAMS_MAX,
            keyboard: KeyboardConfig::default(),
            mouse: PointerConfig::default(),
            touchpad: TouchpadConfig::default(),
            touchscreen: TouchscreenConfig::default(),
            tablets: Vec::new(),
            idle: IdleConfig::default(),
            idle_battery: IdleOverrides::default(),
            power: PowerConfig::default(),
            desktop_icons: true,
            folders: FoldersConfig::default(),
            start_icon: false,
            system_icons: ["documents", "computer", "home", "recycle-bin"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            desktop_widgets: Vec::new(),
            wallpaper: WallpaperConfig::default(),
            screensaver: ScreensaverConfig::default(),
            gpu: None,
            all_gpus: false,
            auto_rotate: true,
            overlay_planes: true,
            shm_gpu_copy: false,
            xwayland_native_scale: false,
            outputs: Vec::new(),
            adaptive_sync: VrrPolicy::Off,
            window_snapping: SnapConfig::default(),
            screenshot: ScreenshotConfig::default(),
            previews: PreviewsConfig::default(),
            osd: OsdConfig::default(),
            lock: LockConfig::default(),
            switcher: SwitcherConfig::default_for(Interface::Classic),
            hot_corner: HotCorner::None,
            gestures: GesturesConfig::default(),
            clipboard: ClipboardConfig::default(),
            focus: FocusConfig::default(),
            notifications: NotificationsConfig::default(),
            sounds: SoundsConfig::default(),
            recent_files: true,
            location: true,
            capture_border: true,
            remote_desktop: crate::remote::RemoteDesktop::default(),
            recording: crate::recording::Recording::default(),
            restart_notice: true,
            drives_on_insert: crate::DRIVES_ON_INSERT.into(),
            low_space_percent: crate::LOW_SPACE_PERCENT,
            bluetooth: BluetoothConfig::default(),
            thumbnail_cache: crate::ThumbnailCache::DEFAULT,
            auto_time_zone: false,
            debug: DebugConfig::default(),
            shortcut_overlay: ShortcutOverlay::default(),
            launcher_files: true,
            launcher_contents: false,
            launcher_windows: true,
            launcher_providers: Vec::new(),
            launcher_providers_off: Vec::new(),
            night_light: NightLightConfig::default(),
            workspaces: WORKSPACES_DEFAULT,
            workspace_names: Vec::new(),
            workspace_animation: SwitchAnimation::default(),
            pager_mark: reprisekit::taskbar::PagerMark::default(),
            wheel_on_desktop: false,
            effects: EffectsConfig::default_for(Interface::Classic),
            accessibility: AccessibilityConfig::default(),
            remember_windows: true,
            window_tabs: true,
            window_shake: false,
            title_double_click: TitleDoubleClick::Maximize,
            dim_inactive: 0,
            hidden_frame_rate: 30,
            session: SessionConfig::default(),
            icons: IconsConfig::default(),
            cursor: CursorConfig::default(),
            toolkits: ToolkitsConfig::default(),
            subpixel: reprisekit::raster::Subpixel::Off,
            text_contrast: reprisekit::text::Contrast::Off,
            interface: Interface::Classic,
            color_scheme: None,
            blue_variant: reprisekit::blue::Variant::Blue,
            glass: reprisekit::glass::Settings::default(),
            mode: ModeConfig::default(),
            dark: false,
            dark_color_scheme: None,
            moved: Vec::new(),
            taskbar: TaskbarConfig::default_for(Interface::Classic),
        }
    }
}

impl Config {
    /// How menus open: None when `menu_fade_ms` is 0 whatever `[effects] menu_animation` says.
    pub fn menu_opening(&self) -> MenuAnimation {
        match self.theme.metrics.menu_fade_ms {
            0 => MenuAnimation::None,
            _ => self.effects.menu_animation,
        }
    }

    /// Whether the look in force is dark: dark mode, or under Classic a dark colour scheme worn in
    /// light mode. Blue and Glass draw their chrome from the mode, so a dark `[colors]` there
    /// leaves them light, but a High Contrast scheme is as dark as the scheme in either mode.
    /// The portal, `REPRISE_MODE` and the look's `mode` key all say this.
    pub fn looks_dark(&self) -> bool {
        match self.glass.contrast {
            Some(c) => c.colors().is_dark(),
            None if self.classic_high_contrast() => self.theme.colors.is_dark(),
            None => {
                self.dark || self.interface == Interface::Classic && self.theme.colors.is_dark()
            }
        }
    }

    /// Whether Classic wears a High Contrast `color_scheme`, which it wears in either mode instead
    /// of `dark_color_scheme`.
    pub fn classic_high_contrast(&self) -> bool {
        self.interface == Interface::Classic
            && (self.color_scheme.as_deref())
                .and_then(reprisekit::glass::contrast::Contrast::named)
                .is_some()
    }

    /// [`Config::looks_dark`] as a light or dark mode.
    pub fn look_mode(&self) -> reprisekit::glass::Mode {
        if self.looks_dark() {
            reprisekit::glass::Mode::Dark
        } else {
            reprisekit::glass::Mode::Light
        }
    }

    pub fn warn_retired(&self) {
        if !self.retired.is_empty() {
            log::warn!(
                "config: {} no longer has an effect; Reprise renders with OpenGL ES \
                 and drives no HDR",
                self.retired.join(", ")
            );
        }
        if self.retired.iter().any(|k| k.ends_with(".color_profile")) {
            log::warn!("config: an output's ICC profile is set with icc_profile, a path");
        }
    }

    fn output(&self, name: &str) -> Option<&OutputConfig> {
        self.outputs.iter().find(|o| o.name == name)
    }

    /// The scale `[[outputs]]` sets; None leaves it to [`crate::displays::default_scale`].
    pub fn scale_for_output_name(&self, name: &str) -> Option<f32> {
        self.output(name).and_then(OutputConfig::set_scale)
    }

    pub fn mode_for_output_name(&self, name: &str) -> Option<OutputMode> {
        self.output(name).and_then(|o| o.mode)
    }

    pub fn adaptive_sync_for_output_name(&self, name: &str) -> VrrPolicy {
        self.output(name)
            .and_then(|o| o.adaptive_sync)
            .unwrap_or(self.adaptive_sync)
    }

    pub fn icc_profile_for_output_name(&self, name: &str) -> Option<&std::path::Path> {
        self.output(name).and_then(|o| o.icc_profile.as_deref())
    }

    pub fn position_for_output_name(&self, name: &str) -> Option<(i32, i32)> {
        self.output(name).and_then(|o| o.position)
    }

    pub fn primary_output_name(&self) -> Option<&str> {
        self.outputs
            .iter()
            .find(|o| o.primary)
            .map(|o| o.name.as_str())
    }

    pub fn transform_for_output_name(&self, name: &str) -> Transform {
        self.output(name).map(|o| o.transform).unwrap_or_default()
    }
}

impl Config {
    pub fn idle_for(&self, on_battery: bool) -> IdleConfig {
        if on_battery {
            self.idle_battery.apply(&self.idle)
        } else {
            self.idle.clone()
        }
    }
}
