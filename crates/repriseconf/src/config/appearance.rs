use reprisekit::interface::Interface;
use reprisekit::raster::Subpixel;
use reprisekit::text::Contrast;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconsConfig {
    pub theme: String,
}

impl Default for IconsConfig {
    fn default() -> Self {
        IconsConfig {
            theme: "hicolor".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontSmoothing {
    #[default]
    Grayscale,
    Subpixel,
    None,
}

impl FontSmoothing {
    pub fn parse(s: &str) -> Option<FontSmoothing> {
        match s {
            "grayscale" => Some(FontSmoothing::Grayscale),
            "subpixel" => Some(FontSmoothing::Subpixel),
            "none" => Some(FontSmoothing::None),
            _ => None,
        }
    }

    /// GNOME's `font-antialiasing` and `font-hinting`.
    pub fn gnome_keys(self) -> (&'static str, &'static str) {
        match self {
            FontSmoothing::Grayscale => ("grayscale", "slight"),
            FontSmoothing::Subpixel => ("rgba", "slight"),
            FontSmoothing::None => ("none", "full"),
        }
    }
}

/// `[fonts] subpixel`'s config value.
pub fn subpixel_name(s: Subpixel) -> &'static str {
    match s {
        Subpixel::Off => "off",
        Subpixel::Auto => "auto",
        Subpixel::Rgb => "rgb",
        Subpixel::Bgr => "bgr",
    }
}

/// `[fonts] subpixel` from its config value.
pub fn parse_subpixel(s: &str) -> Option<Subpixel> {
    match s {
        "off" => Some(Subpixel::Off),
        "auto" => Some(Subpixel::Auto),
        "rgb" => Some(Subpixel::Rgb),
        "bgr" => Some(Subpixel::Bgr),
        _ => None,
    }
}

/// `[fonts] contrast`'s config value.
pub fn contrast_name(c: Contrast) -> &'static str {
    match c {
        Contrast::Off => "off",
        Contrast::Mild => "mild",
        Contrast::Strong => "strong",
    }
}

/// `[fonts] contrast` from its config value.
pub fn parse_contrast(s: &str) -> Option<Contrast> {
    match s {
        "off" => Some(Contrast::Off),
        "mild" => Some(Contrast::Mild),
        "strong" => Some(Contrast::Strong),
        _ => None,
    }
}

pub const TOOLKIT_REPRISE: &str = "reprise";

/// Whether `[metrics] taskbar_height` = `height` keeps the look's own bar, `look_bar` px tall:
/// left out, or set to that height (which Settings leaves out). The own bar keeps Glass's small
/// bar and grows with the text as [`reprisekit::theme::Theme::with_text_size_own_bar`] says.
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

/// `QT_QPA_PLATFORMTHEME` for `configured`: the `generated` tool under "reprise", and under
/// "auto" while one holds the palette (High Contrast); else for either the portal's, or None
/// to keep the value the session `inherited`, which only "reprise" with a tool overrides.
/// Any other value is the named platform theme.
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CursorConfig {
    pub theme: String,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarButtons {
    Combine,
    WhenFull,
    Never,
    Group,
}

impl TaskbarButtons {
    pub fn parse(s: &str) -> Option<TaskbarButtons> {
        match s {
            "combine" => Some(TaskbarButtons::Combine),
            "when_full" => Some(TaskbarButtons::WhenFull),
            "never" => Some(TaskbarButtons::Never),
            "group" => Some(TaskbarButtons::Group),
            _ => None,
        }
    }
}

/// What a double click on a title bar does: `[windows] title_double_click`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TitleDoubleClick {
    #[default]
    Maximize,
    /// Rolls the window up to its title bar, or back down.
    Shade,
    Minimize,
    None,
}

impl TitleDoubleClick {
    pub fn parse(s: &str) -> Option<TitleDoubleClick> {
        match s {
            "maximize" => Some(TitleDoubleClick::Maximize),
            "shade" => Some(TitleDoubleClick::Shade),
            "minimize" => Some(TitleDoubleClick::Minimize),
            "none" => Some(TitleDoubleClick::None),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartMenuStyle {
    Classic,
    Blue,
    Glass,
}

impl StartMenuStyle {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "classic" => Some(Self::Classic),
            "blue" => Some(Self::Blue),
            "glass" => Some(Self::Glass),
            _ => None,
        }
    }
    pub fn default_for(i: Interface) -> Self {
        match i {
            Interface::Classic => Self::Classic,
            Interface::Blue => Self::Blue,
            Interface::Glass => Self::Glass,
        }
    }
}

/// A right-column place the Glass and Blue Start menus show or leave out (`startmenu_places`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartPlace {
    Documents,
    Pictures,
    Music,
    Computer,
    ControlPanel,
    Printers,
    Run,
}

impl StartPlace {
    pub const ALL: [StartPlace; 7] = [
        StartPlace::Documents,
        StartPlace::Pictures,
        StartPlace::Music,
        StartPlace::Computer,
        StartPlace::ControlPanel,
        StartPlace::Printers,
        StartPlace::Run,
    ];

    pub fn name(self) -> &'static str {
        match self {
            StartPlace::Documents => "documents",
            StartPlace::Pictures => "pictures",
            StartPlace::Music => "music",
            StartPlace::Computer => "computer",
            StartPlace::ControlPanel => "control-panel",
            StartPlace::Printers => "printers",
            StartPlace::Run => "run",
        }
    }

    pub fn from_name(s: &str) -> Option<StartPlace> {
        StartPlace::ALL.into_iter().find(|p| p.name() == s)
    }
}

/// The most frequent programs the Glass and Blue Start menus list (`startmenu_programs`): as many
/// as the panel holds.
pub const STARTMENU_PROGRAMS_MAX: u32 = 10;

/// `[taskbar] attention_flash`'s default, in seconds, and its largest value.
pub const ATTENTION_FLASH: u32 = 30;
pub const ATTENTION_FLASH_MAX: u32 = 3600;

#[derive(Clone, Debug, PartialEq)]
pub struct TaskbarConfig {
    pub position: reprisekit::taskbar::Edge,
    pub buttons: TaskbarButtons,
    pub pinned: bool,
    pub small_icons: bool,
    pub show_desktop_button: bool,
    pub peek: bool,
    pub tray_overflow: bool,
    /// A task button shows its program's unread count (`LauncherEntry` `count`).
    pub badges: bool,
    /// With more than one monitor, each bar shows only the buttons of the windows whose frame
    /// centre is on its monitor.
    pub per_monitor_buttons: bool,
    /// Every monitor has a bar; off, only the primary one does and it lists every window.
    pub all_displays: bool,
    /// The tray shows download and upload speed beside the clock.
    pub network_meter: bool,
    /// The clock's calendar lists the picked day's events from evolution-data-server.
    pub calendar_events: bool,
    pub auto_hide: bool,
    pub reveal_on_edge: bool,
    pub reveal_on_keys: bool,
    pub reveal_on_attention: bool,
    /// Seconds a task button whose window wants attention flashes before it stays lit.
    pub attention_flash: u32,
    /// 0 takes the look's own; clamped where used (`barplace::thickness`).
    pub side_width: i32,
    /// Rows of a top or bottom bar, at least 1; clamped where used (`barplace::thickness`).
    pub rows: i32,
    /// The system icons turned off, each once: the clock leaves the bar and the others' tray
    /// items stay off it.
    pub icons_off: Vec<reprisekit::trayart::SystemIcon>,
}

impl TaskbarConfig {
    /// `interface`'s taskbar defaults under the Glass style.
    pub fn default_for(interface: Interface) -> TaskbarConfig {
        TaskbarConfig::default_for_style(interface, reprisekit::glass::Style::Glass)
    }

    /// `interface`'s taskbar defaults; `style` counts only under Glass. Onyx's
    /// bar is the small one with a labelled button per window, without pinned
    /// buttons or the Show desktop strip.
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
    /// `desktops`: entry n is desktop n's own picture, None for the one above.
    pub desktops: Vec<Option<PathBuf>>,
    /// `[[outputs]]` entries with a `wallpaper` or `wallpaper_position` of their own.
    pub outputs: Vec<OutputWallpaper>,
}

/// The `[[outputs]] wallpaper` of an output that shows no picture, whatever the others show.
pub const PLAIN_WALLPAPER: &str = "none";

/// One output's own wallpaper keys from its `[[outputs]]` entry, matched by connector name.
#[derive(Clone, Debug, PartialEq)]
pub struct OutputWallpaper {
    pub name: String,
    /// Shown on every desktop in place of `image`, a desktop's own picture and the slideshow.
    pub image: Option<PathBuf>,
    /// [`PLAIN_WALLPAPER`]: the desktop color alone in their place; `image` is None.
    pub plain: bool,
    pub position: Option<reprisekit::wallpaper::Position>,
}

impl WallpaperConfig {
    /// Desktop `n`'s own picture, if it has one.
    pub fn desktop(&self, n: usize) -> Option<&std::path::Path> {
        self.desktops.get(n)?.as_deref()
    }

    /// What desktop `n` shows: its own picture, else `image`.
    pub fn for_desktop(&self, n: usize) -> Option<&std::path::Path> {
        self.desktop(n).or(self.image.as_deref())
    }

    /// Output `name`'s own picture, which it shows on every desktop.
    pub fn output_image(&self, name: &str) -> Option<&std::path::Path> {
        self.output(name)?.image.as_deref()
    }

    /// The outputs that do not follow the shared picture: each by name with its own, None for the
    /// desktop colour alone ([`PLAIN_WALLPAPER`]).
    pub fn own_pictures(&self) -> impl Iterator<Item = (&str, Option<&std::path::Path>)> {
        (self.outputs.iter())
            .filter(|o| o.plain || o.image.is_some())
            .map(|o| (o.name.as_str(), o.image.as_deref()))
    }

    /// Every picture file named here, built-ins left out.
    pub fn picture_files(&self) -> Vec<PathBuf> {
        (self.image.iter())
            .chain(self.desktops.iter().flatten())
            .chain(self.outputs.iter().filter_map(|o| o.image.as_ref()))
            .filter(|p| p.is_absolute())
            .cloned()
            .collect()
    }

    /// How output `name` places its picture: its own `wallpaper_position`, else `position`.
    pub fn position_for(&self, name: &str) -> reprisekit::wallpaper::Position {
        self.output(name)
            .and_then(|o| o.position)
            .unwrap_or(self.position)
    }

    fn output(&self, name: &str) -> Option<&OutputWallpaper> {
        self.outputs.iter().find(|o| o.name == name)
    }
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

/// `[appearance] mode`: a fixed light or dark look, or dark on a schedule: "night" is night
/// light's hours (sunset to sunrise, or its fixed times, whether or not night light is on),
/// "hours" runs from `dark_from` to `dark_to`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearanceMode {
    #[default]
    Light,
    Dark,
    Night,
    Hours,
}

impl AppearanceMode {
    pub const ALL: [AppearanceMode; 4] = [
        AppearanceMode::Light,
        AppearanceMode::Dark,
        AppearanceMode::Night,
        AppearanceMode::Hours,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            AppearanceMode::Light => "light",
            AppearanceMode::Dark => "dark",
            AppearanceMode::Night => "night",
            AppearanceMode::Hours => "hours",
        }
    }

    pub fn parse(s: &str) -> Option<AppearanceMode> {
        Self::ALL.into_iter().find(|m| m.as_str() == s)
    }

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
        ModeConfig {
            mode: AppearanceMode::Light,
            from: 19 * 60,
            to: 7 * 60,
        }
    }
}

/// The Classic scheme dark mode wears while `[appearance] dark_color_scheme` is unset.
pub const CLASSIC_DARK_SCHEME: &str = "One Dark";
