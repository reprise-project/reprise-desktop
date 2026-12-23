use reprisekit::interface::Interface;
use std::str::FromStr;

#[derive(Clone, Debug, PartialEq)]
pub struct SnapConfig {
    pub enabled: bool,
    pub picker: bool,
    pub bar: bool,
    pub layouts: Vec<reprisekit::snaplayouts::ZoneLayout>,
    /// Logical px from the usable area's edge where a drag snaps; corners reach twice as far.
    pub distance: i32,
}

/// `[window_snapping] distance`'s default: how far in from the usable area's edges a
/// title-bar drag snaps.
pub const SNAP_DISTANCE_DEFAULT: i32 = 30;

pub const SNAP_DISTANCE_MAX: i32 = 100;

/// The most `[windows] dim_inactive` darkens, in percent.
pub const DIM_INACTIVE_MAX: u8 = 40;

/// The most frames a second `[windows] hidden_frame_rate` takes.
pub const HIDDEN_FRAME_RATE_MAX: u32 = 240;

impl Default for SnapConfig {
    fn default() -> Self {
        SnapConfig {
            enabled: true,
            picker: true,
            bar: true,
            layouts: Vec::new(),
            distance: SNAP_DISTANCE_DEFAULT,
        }
    }
}

/// `[screenshot] format`: the saved file's format. The clipboard always takes PNG.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShotFormat {
    #[default]
    Png,
    Jpg,
    Jxl,
}

impl ShotFormat {
    pub const ALL: [ShotFormat; 3] = [ShotFormat::Png, ShotFormat::Jpg, ShotFormat::Jxl];

    /// Also the format's name in `[screenshot] format`.
    pub fn extension(self) -> &'static str {
        match self {
            ShotFormat::Png => "png",
            ShotFormat::Jpg => "jpg",
            ShotFormat::Jxl => "jxl",
        }
    }
}

impl FromStr for ShotFormat {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        (ShotFormat::ALL.into_iter())
            .find(|f| f.extension() == s)
            .ok_or_else(|| format!("screenshot.format {s:?} is not \"png\", \"jpg\" or \"jxl\""))
    }
}

/// `[screenshot] png_compression`: how hard a saved PNG is squeezed; every level is lossless.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PngCompression {
    Fast,
    #[default]
    Default,
    Best,
}

impl PngCompression {
    pub const ALL: [PngCompression; 3] = [
        PngCompression::Fast,
        PngCompression::Default,
        PngCompression::Best,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PngCompression::Fast => "fast",
            PngCompression::Default => "default",
            PngCompression::Best => "best",
        }
    }
}

impl FromStr for PngCompression {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        (PngCompression::ALL.into_iter())
            .find(|c| c.name() == s)
            .ok_or_else(|| {
                format!("screenshot.png_compression {s:?} is not \"fast\", \"default\" or \"best\"")
            })
    }
}

/// `[screenshot] screen`: what `PrtSc` takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShotScreen {
    /// Every screen in one picture.
    #[default]
    All,
    /// The screen under the pointer.
    Pointer,
}

impl ShotScreen {
    pub const ALL: [ShotScreen; 2] = [ShotScreen::All, ShotScreen::Pointer];

    pub const fn name(self) -> &'static str {
        match self {
            ShotScreen::All => "all",
            ShotScreen::Pointer => "pointer",
        }
    }
}

impl FromStr for ShotScreen {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        (ShotScreen::ALL.into_iter())
            .find(|c| c.name() == s)
            .ok_or_else(|| format!("screenshot.screen {s:?} is not \"all\" or \"pointer\""))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotConfig {
    pub save: bool,
    /// Screen recordings carry what plays on the default output.
    pub record_sound: bool,
    /// The sound `record_sound` records has the default source mixed in.
    pub record_microphone: bool,
    pub format: ShotFormat,
    pub png_compression: PngCompression,
    /// 1..=100.
    pub jpg_quality: u8,
    pub jxl_lossless: bool,
    /// 1..=100, used when `jxl_lossless` is off; 100 saves at 99.
    pub jxl_quality: u8,
    /// 1 (fastest) ..= 9 (smallest file).
    pub jxl_effort: u8,
    /// Seconds from a screenshot press to the picture, 0 ..= [`SHOT_DELAY_MAX`].
    pub delay: u8,
    pub screen: ShotScreen,
}

impl ScreenshotConfig {
    /// The saved file's format with its settings, for [`reprisefs::stillfile::encode`].
    pub fn still(&self) -> reprisefs::stillfile::Still {
        use reprisefs::stillfile::{PngLevel, Still};
        match self.format {
            ShotFormat::Png => Still::Png(match self.png_compression {
                PngCompression::Fast => PngLevel::Fast,
                PngCompression::Default => PngLevel::Default,
                PngCompression::Best => PngLevel::Best,
            }),
            ShotFormat::Jpg => Still::Jpg(self.jpg_quality),
            ShotFormat::Jxl => Still::Jxl(reprisefs::stillfile::Jxl {
                lossless: self.jxl_lossless,
                quality: self.jxl_quality,
                effort: self.jxl_effort,
            }),
        }
    }
}

/// The longest `[screenshot] delay`, in seconds; a longer one is cut to it.
pub const SHOT_DELAY_MAX: u8 = 10;

impl Default for ScreenshotConfig {
    fn default() -> Self {
        ScreenshotConfig {
            save: true,
            record_sound: false,
            record_microphone: false,
            format: ShotFormat::Png,
            png_compression: PngCompression::Default,
            jpg_quality: 90,
            jxl_lossless: true,
            jxl_quality: 90,
            jxl_effort: 7,
            delay: 0,
            screen: ShotScreen::All,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DebugConfig {
    pub overlay: bool,
    pub overlay_in_captures: bool,
}

/// `[osd]`: what shows the on-screen panel when it changes, besides the media keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OsdConfig {
    pub caps_lock: bool,
    pub num_lock: bool,
    /// The keyboard layout, on a switch the person makes.
    pub layout: bool,
}

impl Default for OsdConfig {
    fn default() -> Self {
        OsdConfig {
            caps_lock: true,
            num_lock: true,
            layout: true,
        }
    }
}

/// `[folders]`: how Explorer and the desktop open and list files (Explorer's Folder Options).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldersConfig {
    /// A folder opened from Explorer's view gets a window of its own.
    pub new_window: bool,
    /// Pointing at an item selects it and a click opens it.
    pub single_click: bool,
    pub show_hidden: bool,
    /// Explorer and the desktop hide a known file type's extension.
    pub hide_extensions: bool,
    /// Explorer shows an item's infotip when the pointer rests on it.
    pub tips: bool,
}

impl Default for FoldersConfig {
    fn default() -> Self {
        FoldersConfig {
            new_window: false,
            single_click: false,
            show_hidden: false,
            hide_extensions: false,
            tips: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewsConfig {
    pub taskbar: bool,
    pub fps: u32,
}

/// `[switcher] size` by name.
pub fn switcher_size(name: &str) -> Option<reprisekit::switcher::Size> {
    use reprisekit::switcher::Size;
    Some(match name {
        "small" => Size::Small,
        "medium" => Size::Medium,
        "large" => Size::Large,
        "huge" => Size::Huge,
        _ => return None,
    })
}

/// Ceiling of `[previews] fps`: a common output's refresh.
pub const PREVIEW_FPS_MAX: u32 = 60;

impl Default for PreviewsConfig {
    fn default() -> Self {
        PreviewsConfig {
            taskbar: true,
            fps: 10,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HotCorner {
    #[default]
    None,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl HotCorner {
    pub const ALL: [HotCorner; 5] = [
        HotCorner::None,
        HotCorner::TopLeft,
        HotCorner::TopRight,
        HotCorner::BottomLeft,
        HotCorner::BottomRight,
    ];

    pub fn name(self) -> &'static str {
        match self {
            HotCorner::None => "none",
            HotCorner::TopLeft => "top-left",
            HotCorner::TopRight => "top-right",
            HotCorner::BottomLeft => "bottom-left",
            HotCorner::BottomRight => "bottom-right",
        }
    }

    pub fn from_name(s: &str) -> Option<HotCorner> {
        HotCorner::ALL.into_iter().find(|c| c.name() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GesturesConfig {
    pub enabled: bool,
    pub fingers: u32,
    /// libinput swipe units for the whole way.
    pub distance: u32,
    /// Percent of the way past which a released swipe commits.
    pub commit_at: u32,
    /// Swipe units per second that make a release a flick.
    pub flick_speed: u32,
}

impl Default for GesturesConfig {
    fn default() -> Self {
        GesturesConfig {
            enabled: true,
            fingers: 3,
            distance: 400,
            commit_at: 30,
            flick_speed: 300,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitcherStyle {
    #[default]
    Icons,
    Thumbnails,
}

impl FromStr for SwitcherStyle {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "icons" => Ok(SwitcherStyle::Icons),
            "thumbnails" => Ok(SwitcherStyle::Thumbnails),
            other => Err(format!(
                "switcher.style {other:?} is not \"icons\" or \"thumbnails\""
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitcherConfig {
    pub style: SwitcherStyle,
    pub preview: bool,
    pub desktop: bool,
    pub peek: bool,
    pub flip: bool,
    pub size: reprisekit::switcher::Size,
}

impl SwitcherConfig {
    /// `interface`'s switcher defaults, kept in sync with `Settings::for_interface` in reprise-settings.
    pub fn default_for(interface: Interface) -> SwitcherConfig {
        let glass = interface == Interface::Glass;
        SwitcherConfig {
            style: if glass {
                SwitcherStyle::Thumbnails
            } else {
                SwitcherStyle::Icons
            },
            preview: true,
            desktop: glass,
            peek: glass,
            flip: glass,
            size: reprisekit::switcher::Size::Small,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionConfig {
    pub restore: bool,
    pub exclude: Vec<String>,
    /// Log Off ends every app scope Reprise started and every process left in the login session,
    /// windowless ones too.
    pub end_processes: bool,
}

impl Default for SessionConfig {
    fn default() -> Self {
        SessionConfig {
            restore: true,
            exclude: Vec::new(),
            end_processes: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardConfig {
    pub history: bool,
    pub terminal_apps: Vec<String>,
    /// Sandboxed (Flatpak) app ids that may use the clipboard managers'
    /// data control protocols, which read the clipboard at any time.
    pub trusted_apps: Vec<String>,
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        ClipboardConfig {
            history: true,
            terminal_apps: [
                "reprise.terminal",
                "foot",
                "kitty",
                "Alacritty",
                "org.wezfurlong.wezterm",
                "com.mitchellh.ghostty",
                "org.gnome.Console",
                "konsole",
                "xterm",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            trusted_apps: Vec::new(),
        }
    }
}

/// `[focus] prompts`' default: the KDE wallet's and the KDE file transfers' password services.
pub const DEFAULT_PROMPTS: &[&str] = &["ksecretd", "kiod6"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusConfig {
    /// Programs whose modal dialogs take the keyboard right after the user's input
    /// ([`prompt_matches`]).
    pub prompts: Vec<String>,
}

impl Default for FocusConfig {
    fn default() -> Self {
        FocusConfig {
            prompts: DEFAULT_PROMPTS.iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// Whether `[focus] prompts` entry `entry` names the program file `exe` (a `/proc/PID/exe`
/// target). An absolute path names that file. A bare name names a file of that name a package
/// installed: under `/usr`, outside `/usr/local`. This keeps a copy in the user's home from
/// matching by accident; docs/security.md "Focus" says what it cannot stop.
pub fn prompt_matches(entry: &str, exe: &[u8]) -> bool {
    // The kernel appends " (deleted)" once an upgrade replaces the file.
    let exe = exe.strip_suffix(b" (deleted)").unwrap_or(exe);
    if entry.starts_with('/') {
        return exe == entry.as_bytes();
    }
    if entry.is_empty() || entry.contains('/') {
        return false;
    }
    let dir = exe
        .strip_suffix(entry.as_bytes())
        .and_then(|d| d.strip_suffix(b"/"));
    dir.is_some_and(|d| {
        d.starts_with(b"/usr/") && d != b"/usr/local" && !d.starts_with(b"/usr/local/")
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationsConfig {
    pub sound: bool,
    /// (from, to) in minutes after local midnight; `to` before `from` runs past midnight.
    pub quiet_hours: Option<(u32, u32)>,
    /// Do Not Disturb turns itself on while a window is full screen, on any screen, and while the
    /// screen is shared.
    pub auto_dnd: bool,
    /// Programs whose balloons stay in the history only, by desktop entry id or app name.
    pub no_balloons: Vec<String>,
    /// Programs whose balloons play no sound.
    pub no_sounds: Vec<String>,
}

impl NotificationsConfig {
    /// Whether `minute` (after local midnight) falls in the quiet hours.
    pub fn quiet_at(&self, minute: u32) -> bool {
        match self.quiet_hours {
            Some((from, to)) if from <= to => (from..to).contains(&minute),
            Some((from, to)) => minute >= from || minute < to,
            None => false,
        }
    }

    /// Whether `program` (a desktop entry id or app name) raises balloons.
    pub fn shows_balloons(&self, program: &str) -> bool {
        !program_listed(&self.no_balloons, program)
    }

    pub fn plays_sounds(&self, program: &str) -> bool {
        !program_listed(&self.no_sounds, program)
    }
}

/// Whether `list` names `program`, ignoring ASCII case.
pub fn program_listed(list: &[String], program: &str) -> bool {
    list.iter().any(|p| same_program(p, program))
}

/// Whether `listed`, a key from a `[notifications]` list, names `program`, ignoring ASCII case:
/// `program` itself or the app id of a file it may have, so a key may lack the `.desktop` its
/// program's `desktop-entry` hint ends in.
pub fn same_program(listed: &str, program: &str) -> bool {
    let files = reprisefs::apps::AppId::new(program).map(|p| p.desktop_ids());
    listed.eq_ignore_ascii_case(program)
        || (files.iter().flatten()).any(|d| d.app_id().is_like(listed))
}

/// Add `program` to `list` (`on`) or take every spelling of it out; true when `list` changed.
pub fn set_program_listed(list: &mut Vec<String>, program: &str, on: bool) -> bool {
    if on == program_listed(list, program) {
        return false;
    }
    if on {
        list.push(program.to_string());
    } else {
        list.retain(|p| !same_program(p, program));
    }
    true
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        NotificationsConfig {
            sound: true,
            quiet_hours: None,
            auto_dnd: true,
            no_balloons: Vec::new(),
            no_sounds: Vec::new(),
        }
    }
}

/// `[sounds]`: the theme notifications and the bell play from, whether the bell sounds, and
/// whether playback volumes may go past 100 %.
/// `[bluetooth]`: reprise-bluetooth warns once when a connected device's battery drops to
/// `battery_warning` percent (0 turns it off, clamped to 0..=[`crate::BT_BATTERY_MAX`]), and
/// `receive_files` lets a paired device offer files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BluetoothConfig {
    pub battery_warning: u8,
    pub receive_files: bool,
}

impl Default for BluetoothConfig {
    fn default() -> Self {
        BluetoothConfig {
            battery_warning: crate::BT_BATTERY_WARNING,
            receive_files: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundsConfig {
    /// An XDG sound theme name.
    pub theme: String,
    pub bell: bool,
    /// Log on and off, error and warning boxes, devices, the Recycle Bin, screenshots, the charger.
    pub events: bool,
    pub allow_boost: bool,
    pub on_connect: OnConnect,
}

impl Default for SoundsConfig {
    fn default() -> Self {
        SoundsConfig {
            theme: "freedesktop".into(),
            bell: true,
            events: true,
            allow_boost: false,
            on_connect: OnConnect::default(),
        }
    }
}

/// `[sounds] on_connect`: which defaults an audio device takes when it connects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnConnect {
    #[default]
    Playback,
    PlaybackAndRecording,
    /// WirePlumber's own choice stands.
    Keep,
}

impl OnConnect {
    pub const ALL: [OnConnect; 3] = [
        OnConnect::Playback,
        OnConnect::PlaybackAndRecording,
        OnConnect::Keep,
    ];

    /// The value the config file spells it as.
    pub fn key(self) -> &'static str {
        match self {
            OnConnect::Playback => "playback",
            OnConnect::PlaybackAndRecording => "playback_and_recording",
            OnConnect::Keep => "keep",
        }
    }

    pub fn parse(s: &str) -> Option<OnConnect> {
        OnConnect::ALL.into_iter().find(|c| c.key() == s)
    }
}

pub const WORKSPACES_DEFAULT: usize = 4;

pub const WORKSPACES_MAX: usize = 16;

/// Desktop `n`'s name in `names` (`[workspaces] names`), "Desktop n+1" without one.
pub fn desktop_name(names: &[String], n: usize) -> String {
    match names.get(n).map(|s| s.trim()) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => format!("Desktop {}", n + 1),
    }
}
