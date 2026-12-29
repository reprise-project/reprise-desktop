use super::read::within;
use reprisekit::interface::Interface;
use reprisekit::trayart::SystemIcon;
use serde::{Deserialize, Deserializer, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IconsConfig {
    pub theme: String,
}

impl Default for IconsConfig {
    fn default() -> Self {
        IconsConfig { theme: "hicolor".into() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolkitsConfig {
    pub gtk_theme: String,
    pub qt_platform_theme: String,
    pub font_smoothing: FontSmoothing,
    pub gtk4_colors: bool,
}

pub const TOOLKIT_AUTO: &str = "auto";

impl Default for ToolkitsConfig {
    fn default() -> Self {
        ToolkitsConfig {
            gtk_theme: TOOLKIT_AUTO.into(),
            qt_platform_theme: TOOLKIT_AUTO.into(),
            font_smoothing: FontSmoothing::Grayscale,
            gtk4_colors: false,
        }
    }
}

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum FontSmoothing {
        #[default]
        Grayscale = "grayscale",
        Subpixel = "subpixel",
        None = "none",
    }
}

impl FontSmoothing {
    /// GNOME's `font-antialiasing` and `font-hinting`.
    pub fn gnome_keys(self) -> (&'static str, &'static str) {
        match self {
            FontSmoothing::Grayscale => ("grayscale", "slight"),
            FontSmoothing::Subpixel => ("rgba", "slight"),
            FontSmoothing::None => ("none", "full"),
        }
    }
}

pub const TOOLKIT_REPRISE: &str = "reprise";

/// Whether `[metrics] taskbar_height` = `height` keeps the look's own bar, `look_bar` px tall,
/// which grows with the text ([`reprisekit::theme::Theme::with_text_size_own_bar`]).
pub fn own_taskbar(height: Option<i32>, look_bar: i32) -> bool {
    height.is_none_or(|h| h == look_bar)
}

/// The GTK theme for `configured`: "reprise" is the `generated` slot, "auto" (or
/// "reprise" with nothing written) is Adwaita or its dark variant; else the named theme.
pub fn resolve_gtk_theme<'a>(
    configured: &'a str,
    dark: bool,
    generated: Option<&'static str>,
) -> &'a str {
    match (configured, generated) {
        (TOOLKIT_REPRISE, Some(g)) => g,
        (TOOLKIT_AUTO | TOOLKIT_REPRISE, _) if dark => "Adwaita-dark",
        (TOOLKIT_AUTO | TOOLKIT_REPRISE, _) => "Adwaita",
        (t, _) => t,
    }
}

/// `QT_QPA_PLATFORMTHEME` for `configured`. Under "auto" there is a `generated` tool only while
/// High Contrast holds the palette. None keeps the session's `inherited` value, which only
/// "reprise" with a tool overrides.
pub fn resolve_qt<'a>(
    configured: &'a str,
    generated: Option<&'static str>,
    inherited: bool,
) -> Option<&'a str> {
    match (configured, generated) {
        (TOOLKIT_REPRISE, Some(g)) => Some(g),
        (TOOLKIT_AUTO | TOOLKIT_REPRISE, _) if inherited => None,
        (TOOLKIT_AUTO, Some(g)) => Some(g),
        (TOOLKIT_AUTO | TOOLKIT_REPRISE, _) => Some("xdgdesktopportal"),
        (t, _) => Some(t),
    }
}

/// `[cursor]`: the XCursor theme and size. An empty theme or size 0 keeps the
/// session's `XCURSOR_THEME` / `XCURSOR_SIZE`, else `default` at 24 px.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CursorConfig {
    pub theme: String,
    #[serde(deserialize_with = "within::<0, { CURSOR_SIZE_MAX as i64 }, _, _>")]
    pub size: u32,
}

pub const CURSOR_SIZE_MAX: u32 = 256;

impl CursorConfig {
    pub fn resolve(&self, env: impl Fn(&str) -> Option<String>) -> (String, u32) {
        let theme = Some(self.theme.clone())
            .filter(|t| !t.is_empty())
            .or_else(|| env("XCURSOR_THEME").filter(|t| !t.is_empty()))
            .unwrap_or_else(|| "default".into());
        let size = Some(self.size)
            .filter(|s| *s > 0)
            .or_else(|| {
                env("XCURSOR_SIZE")
                    .and_then(|s| s.trim().parse().ok())
                    .filter(|s| (1..=CURSOR_SIZE_MAX).contains(s))
            })
            .unwrap_or(24);
        (theme, size)
    }

    pub fn effective(&self) -> (String, u32) {
        self.resolve(|k| std::env::var(k).ok())
    }
}

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum TaskbarButtons {
        Combine = "combine",
        WhenFull = "when_full",
        Never = "never",
        Group = "group",
    }
}

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum TitleDoubleClick {
        #[default]
        Maximize = "maximize",
        /// Rolls the window up to its title bar, or back down.
        Shade = "shade",
        Minimize = "minimize",
        None = "none",
    }
}

reprisexdg::names! {
    /// A right-column place the Glass and Blue Start menus show or leave out (`startmenu_places`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum StartPlace {
        Documents = "documents",
        Pictures = "pictures",
        Music = "music",
        Computer = "computer",
        ControlPanel = "control-panel",
        Printers = "printers",
        Run = "run",
    }
}

/// As many as the panel holds.
pub const STARTMENU_PROGRAMS_MAX: u32 = 10;

/// `[taskbar] attention_flash`'s default, in seconds, and its largest value.
pub const ATTENTION_FLASH: u32 = 30;
pub const ATTENTION_FLASH_MAX: u32 = 3600;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskbarConfig {
    pub position: reprisekit::taskbar::Edge,
    pub buttons: TaskbarButtons,
    pub pinned: bool,
    pub small_icons: bool,
    pub show_desktop_button: bool,
    pub peek: bool,
    pub tray_overflow: bool,
    pub badges: bool,
    pub per_monitor_buttons: bool,
    pub all_displays: bool,
    pub network_meter: bool,
    pub calendar_events: bool,
    pub auto_hide: bool,
    pub reveal_on_edge: bool,
    pub reveal_on_keys: bool,
    pub reveal_on_attention: bool,
    /// Seconds a task button whose window wants attention flashes before it stays lit.
    #[serde(deserialize_with = "within::<0, { ATTENTION_FLASH_MAX as i64 }, _, _>")]
    pub attention_flash: u32,
    /// 0 takes the look's own; clamped where used (`barplace::thickness`).
    #[serde(deserialize_with = "within::<0, { i32::MAX as i64 }, _, _>")]
    pub side_width: i32,
    /// Rows of a top or bottom bar, at least 1; clamped where used (`barplace::thickness`).
    #[serde(deserialize_with = "within::<1, { i32::MAX as i64 }, _, _>")]
    pub rows: i32,
    #[serde(deserialize_with = "icons_off")]
    pub icons_off: Vec<SystemIcon>,
}

/// Each once. An unknown name is skipped, so one from a later build leaves the rest of the file
/// readable; the tray's write keeps it.
fn icons_off<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<SystemIcon>, D::Error> {
    static WARNED: AtomicBool = AtomicBool::new(false);
    let mut off = Vec::new();
    for name in Vec::<String>::deserialize(d)? {
        match SystemIcon::named(&name) {
            Some(icon) if off.contains(&icon) => {}
            Some(icon) => off.push(icon),
            None if WARNED.swap(true, Relaxed) => {}
            None => {
                log::warn!("config: [taskbar] icons_off: {name:?} is unknown and is left out")
            }
        }
    }
    Ok(off)
}

impl TaskbarConfig {
    /// `interface`'s taskbar defaults under the Glass style.
    pub fn default_for(interface: Interface) -> TaskbarConfig {
        TaskbarConfig::default_for_style(interface, reprisekit::glass::Style::Glass)
    }

    /// `interface`'s taskbar defaults; `style` counts only under Glass.
    pub fn default_for_style(
        interface: Interface,
        style: reprisekit::glass::Style,
    ) -> TaskbarConfig {
        let glass = interface == Interface::Glass;
        let onyx = glass && style == reprisekit::glass::Style::Onyx;
        TaskbarConfig {
            position: reprisekit::taskbar::Edge::Bottom,
            buttons: if onyx {
                TaskbarButtons::Never
            } else if glass {
                TaskbarButtons::Combine
            } else {
                TaskbarButtons::WhenFull
            },
            pinned: glass && !onyx,
            small_icons: onyx,
            show_desktop_button: glass && !onyx,
            peek: glass,
            tray_overflow: true,
            badges: true,
            per_monitor_buttons: false,
            all_displays: true,
            network_meter: false,
            calendar_events: true,
            auto_hide: false,
            reveal_on_edge: true,
            reveal_on_keys: true,
            reveal_on_attention: true,
            attention_flash: ATTENTION_FLASH,
            side_width: 0,
            rows: 1,
            icons_off: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WallpaperConfig {
    /// A picture file, or a built-in's `reprise:` URI (`builtin_path`).
    pub image: Option<PathBuf>,
    pub position: reprisekit::wallpaper::Position,
    pub slideshow: Option<PathBuf>,
    pub interval: u32,
    pub shuffle: bool,
    pub water: reprisekit::water::Water,
    pub water_rate: reprisekit::water::Rate,
    /// `desktops`: entry n is for desktop n.
    pub desktops: Vec<DesktopWallpaper>,
    /// `[[outputs]]` entries with a `wallpaper` or `wallpaper_position` of their own.
    pub outputs: Vec<OutputWallpaper>,
}

/// The `[[outputs]] wallpaper` or `[wallpaper] desktops` entry of an output or a desktop that shows
/// no picture, whatever the others show.
pub const PLAIN_WALLPAPER: &str = "none";

#[derive(Clone, Debug, PartialEq)]
pub enum DesktopWallpaper {
    /// The slideshow's or `[wallpaper] image`.
    Shared,
    /// [`PLAIN_WALLPAPER`].
    Plain,
    Own(PathBuf),
}

/// One output's own wallpaper keys from its `[[outputs]]` entry.
#[derive(Clone, Debug, PartialEq)]
pub struct OutputWallpaper {
    pub name: String,
    /// As [`super::OutputConfig::monitor`].
    pub monitor: Option<String>,
    /// Shown on every desktop in place of `image`, a desktop's own picture and the slideshow.
    pub image: Option<PathBuf>,
    /// [`PLAIN_WALLPAPER`]: the desktop color alone in their place; `image` is None.
    pub plain: bool,
    pub position: Option<reprisekit::wallpaper::Position>,
}

impl WallpaperConfig {
    pub fn desktop(&self, n: usize) -> &DesktopWallpaper {
        self.desktops.get(n).unwrap_or(&DesktopWallpaper::Shared)
    }

    pub fn for_desktop(&self, n: usize) -> Option<&std::path::Path> {
        match self.desktop(n) {
            DesktopWallpaper::Own(picture) => Some(picture),
            DesktopWallpaper::Plain => None,
            DesktopWallpaper::Shared => self.image.as_deref(),
        }
    }

    /// The outputs that do not follow the shared picture.
    pub fn own_pictures(&self) -> impl Iterator<Item = &OutputWallpaper> {
        self.outputs.iter().filter(|o| o.plain || o.image.is_some())
    }

    /// Every picture file named here, built-ins left out.
    pub fn picture_files(&self) -> Vec<PathBuf> {
        let own = self.desktops.iter().filter_map(|d| match d {
            DesktopWallpaper::Own(picture) => Some(picture),
            DesktopWallpaper::Plain | DesktopWallpaper::Shared => None,
        });
        (self.image.iter())
            .chain(own)
            .chain(self.outputs.iter().filter_map(|o| o.image.as_ref()))
            .filter(|p| p.is_absolute())
            .cloned()
            .collect()
    }

    /// On the monitor `id` on `connector`.
    pub fn position_for(&self, connector: &str, id: &str) -> reprisekit::wallpaper::Position {
        let own = wallpaper_entry(&self.outputs, connector, id).and_then(|o| o.position);
        own.unwrap_or(self.position)
    }
}

/// The one of `outputs` that counts for the monitor `id` on `connector`
/// ([`crate::outputs::entry_for`]).
pub fn wallpaper_entry<'a>(
    outputs: &'a [OutputWallpaper],
    connector: &str,
    id: &str,
) -> Option<&'a OutputWallpaper> {
    let keys = outputs.iter().map(|o| (o.name.as_str(), o.monitor.as_deref()));
    crate::outputs::entry_for(keys, connector, id).map(|i| &outputs[i])
}

impl Default for WallpaperConfig {
    fn default() -> WallpaperConfig {
        WallpaperConfig {
            image: None,
            position: Default::default(),
            slideshow: None,
            interval: 30,
            shuffle: false,
            water: Default::default(),
            water_rate: Default::default(),
            desktops: Vec::new(),
            outputs: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScreensaverConfig {
    pub kind: reprisekit::saver::Kind,
    pub options: reprisekit::saver::Options,
    pub folder: Option<PathBuf>,
}

reprisexdg::names! {
    /// "night" runs night light's hours, whether or not it is on; "hours" from `dark_from` to
    /// `dark_to`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum AppearanceMode {
        #[default]
        Light = "light",
        Dark = "dark",
        Night = "night",
        Hours = "hours",
    }
}

impl AppearanceMode {
    pub fn scheduled(self) -> bool {
        matches!(self, AppearanceMode::Night | AppearanceMode::Hours)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeConfig {
    pub mode: AppearanceMode,
    /// `dark_from` and `dark_to`, minutes after local midnight; `to` at or before `from` is the next day's.
    pub from: u32,
    pub to: u32,
}

impl Default for ModeConfig {
    fn default() -> Self {
        ModeConfig { mode: AppearanceMode::Light, from: 19 * 60, to: 7 * 60 }
    }
}

/// The Classic scheme dark mode wears while `[appearance] dark_color_scheme` is unset.
pub const CLASSIC_DARK_SCHEME: &str = "One Dark";
