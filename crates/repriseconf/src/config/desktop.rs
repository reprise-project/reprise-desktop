use super::read::{clamped, within};
use reprisefs::stillfile::PngLevel;
use reprisekit::interface::Interface;
use reprisekit::tr;
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, PartialEq)]
pub struct SnapConfig {
    pub enabled: bool,
    pub picker: bool,
    pub bar: bool,
    pub layouts: Vec<reprisekit::snaplayouts::ZoneLayout>,
    /// Logical px from the usable area's edge where a drag snaps; corners reach twice as far.
    pub distance: i32,
}

pub const SNAP_DISTANCE_DEFAULT: i32 = 30;

pub const SNAP_DISTANCE_MAX: i32 = 100;

pub const DIM_INACTIVE_MAX: u8 = 40;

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

reprisexdg::names! {
    /// `[screenshot] format`: the saved file's format. The clipboard always takes PNG.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum ShotFormat {
        #[default]
        Png = "png",
        Jpg = "jpg",
        Jxl = "jxl",
    }
}

reprisexdg::names! {
    /// `[screenshot] screen`: what `PrtSc` takes.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum ShotScreen {
        #[default]
        All = "all",
        /// The screen under the pointer.
        Pointer = "pointer",
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScreenshotConfig {
    pub save: bool,
    pub record_sound: bool,
    pub record_microphone: bool,
    pub format: ShotFormat,
    pub png_compression: PngLevel,
    /// 1..=100.
    #[serde(deserialize_with = "within::<1, 100, _, _>")]
    pub jpg_quality: u8,
    pub jxl_lossless: bool,
    /// 1..=100, used when `jxl_lossless` is off; 100 saves at 99.
    #[serde(deserialize_with = "within::<1, 100, _, _>")]
    pub jxl_quality: u8,
    /// 1 (fastest) ..= 9 (smallest file).
    #[serde(deserialize_with = "within::<1, 9, _, _>")]
    pub jxl_effort: u8,
    /// Seconds from a screenshot press to the picture, 0 ..= [`SHOT_DELAY_MAX`].
    #[serde(deserialize_with = "clamped::<0, { SHOT_DELAY_MAX as i64 }, _, _>")]
    pub delay: u8,
    pub screen: ShotScreen,
}

impl ScreenshotConfig {
    pub fn still(&self) -> reprisefs::stillfile::Still {
        use reprisefs::stillfile::Still;
        match self.format {
            ShotFormat::Png => Still::Png(self.png_compression),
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
            png_compression: PngLevel::Default,
            jpg_quality: 90,
            jxl_lossless: true,
            jxl_quality: 90,
            jxl_effort: 7,
            delay: 0,
            screen: ShotScreen::All,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DebugConfig {
    pub overlay: bool,
    pub overlay_in_captures: bool,
}

/// `[osd]`: what shows the on-screen panel when it changes, besides the media keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OsdConfig {
    pub caps_lock: bool,
    pub num_lock: bool,
    /// The keyboard layout, on a switch the person makes.
    pub layout: bool,
}

impl Default for OsdConfig {
    fn default() -> Self {
        OsdConfig { caps_lock: true, num_lock: true, layout: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FoldersConfig {
    pub new_window: bool,
    pub single_click: bool,
    pub show_hidden: bool,
    pub hide_extensions: bool,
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

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PreviewsConfig {
    pub taskbar: bool,
    #[serde(deserialize_with = "within::<1, { PREVIEW_FPS_MAX as i64 }, _, _>")]
    pub fps: u32,
}

/// Ceiling of `[previews] fps`: a common output's refresh.
pub const PREVIEW_FPS_MAX: u32 = 60;

impl Default for PreviewsConfig {
    fn default() -> Self {
        PreviewsConfig { taskbar: true, fps: 10 }
    }
}

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum HotCorner {
        #[default]
        None = "none",
        TopLeft = "top-left",
        TopRight = "top-right",
        BottomLeft = "bottom-left",
        BottomRight = "bottom-right",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GesturesConfig {
    pub enabled: bool,
    #[serde(deserialize_with = "within::<3, 4, _, _>")]
    pub fingers: u32,
    /// libinput swipe units for the whole way.
    #[serde(deserialize_with = "within::<100, 2000, _, _>")]
    pub distance: u32,
    /// Percent of the way past which a released swipe commits.
    #[serde(deserialize_with = "within::<5, 95, _, _>")]
    pub commit_at: u32,
    /// Swipe units per second that make a release a flick.
    #[serde(deserialize_with = "within::<50, 5000, _, _>")]
    pub flick_speed: u32,
}

impl Default for GesturesConfig {
    fn default() -> Self {
        GesturesConfig { enabled: true, fingers: 3, distance: 400, commit_at: 30, flick_speed: 300 }
    }
}

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum SwitcherStyle {
        #[default]
        Icons = "icons",
        Thumbnails = "thumbnails",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwitcherConfig {
    pub style: SwitcherStyle,
    pub preview: bool,
    pub desktop: bool,
    pub peek: bool,
    pub flip: bool,
    pub size: reprisekit::switcher::Size,
}

impl SwitcherConfig {
    pub fn default_for(interface: Interface) -> SwitcherConfig {
        let glass = interface == Interface::Glass;
        SwitcherConfig {
            style: if glass { SwitcherStyle::Thumbnails } else { SwitcherStyle::Icons },
            preview: true,
            desktop: glass,
            peek: glass,
            flip: glass,
            size: reprisekit::switcher::Size::Small,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SessionConfig {
    pub restore: bool,
    pub exclude: Vec<String>,
    pub end_processes: bool,
}

impl Default for SessionConfig {
    fn default() -> Self {
        SessionConfig { restore: true, exclude: Vec::new(), end_processes: true }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClipboardConfig {
    pub history: bool,
    pub terminal_apps: Vec<String>,
    /// Sandboxed (Flatpak) app ids that may read the clipboard at any time through data control.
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

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FocusConfig {
    /// Programs whose modal dialogs take the keyboard right after the user's input
    /// ([`prompt_matches`]).
    pub prompts: Vec<String>,
}

impl Default for FocusConfig {
    fn default() -> Self {
        FocusConfig { prompts: DEFAULT_PROMPTS.iter().map(|s| s.to_string()).collect() }
    }
}

/// Whether `[focus] prompts` entry `entry` names the program file `exe` (a `/proc/PID/exe` target):
/// an absolute path that file, a bare name one under `/usr` but not `/usr/local`, so a copy in the
/// user's home can't match by accident (docs/security.md "Focus").
pub fn prompt_matches(entry: &str, exe: &[u8]) -> bool {
    // The kernel appends " (deleted)" once an upgrade replaces the file.
    let exe = exe.strip_suffix(b" (deleted)").unwrap_or(exe);
    if entry.starts_with('/') {
        return exe == entry.as_bytes();
    }
    if entry.is_empty() || entry.contains('/') {
        return false;
    }
    let dir = exe.strip_suffix(entry.as_bytes()).and_then(|d| d.strip_suffix(b"/"));
    dir.is_some_and(|d| {
        d.starts_with(b"/usr/") && d != b"/usr/local" && !d.starts_with(b"/usr/local/")
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NotificationsConfig {
    pub sound: bool,
    /// (from, to) in minutes after local midnight; `to` before `from` runs past midnight.
    #[serde(deserialize_with = "quiet_hours")]
    pub quiet_hours: Option<(u32, u32)>,
    pub auto_dnd: bool,
    /// Programs whose balloons stay in the history only, by desktop entry id or app name.
    pub no_balloons: Vec<String>,
    pub no_sounds: Vec<String>,
}

/// `["from", "to"]`, or `[]` for none.
fn quiet_hours<'de, D: Deserializer<'de>>(d: D) -> Result<Option<(u32, u32)>, D::Error> {
    let hours = Vec::<String>::deserialize(d)?;
    let times: Option<Vec<u32>> = hours.iter().map(|t| super::parse_hhmm(t)).collect();
    match times.as_deref() {
        Some([]) => Ok(None),
        Some(&[from, to]) if from != to => Ok(Some((from, to))),
        _ => Err(D::Error::custom("is [\"22:00\", \"07:00\"], two times apart, or [] for none")),
    }
}

impl NotificationsConfig {
    pub fn quiet_at(&self, minute: u32) -> bool {
        match self.quiet_hours {
            Some((from, to)) if from <= to => (from..to).contains(&minute),
            Some((from, to)) => minute >= from || minute < to,
            None => false,
        }
    }

    pub fn shows_balloons(&self, program: &str) -> bool {
        !program_listed(&self.no_balloons, program)
    }

    pub fn plays_sounds(&self, program: &str) -> bool {
        !program_listed(&self.no_sounds, program)
    }
}

pub fn program_listed(list: &[String], program: &str) -> bool {
    list.iter().any(|p| same_program(p, program))
}

/// Whether `listed`, a key from a `[notifications]` list, names `program`, ignoring ASCII case. The
/// key may lack the `.desktop` its program's `desktop-entry` hint ends in.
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

/// `battery_warning` is a percentage, 0 for off, clamped to 0..=[`crate::BT_BATTERY_MAX`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BluetoothConfig {
    #[serde(deserialize_with = "clamped::<0, { crate::BT_BATTERY_MAX as i64 }, _, _>")]
    pub battery_warning: u8,
    pub receive_files: bool,
}

impl Default for BluetoothConfig {
    fn default() -> Self {
        BluetoothConfig { battery_warning: crate::BT_BATTERY_WARNING, receive_files: false }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SoundsConfig {
    /// An XDG sound theme name.
    #[serde(deserialize_with = "sound_theme")]
    pub theme: String,
    pub bell: bool,
    pub events: bool,
    pub allow_boost: bool,
    pub on_connect: OnConnect,
}

fn sound_theme<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let t = String::deserialize(d)?;
    if t.is_empty() || t.contains('/') || t.starts_with('.') {
        return Err(D::Error::custom(format_args!("{t:?} is not a sound theme name")));
    }
    Ok(t)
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

reprisexdg::names! {
    /// `[sounds] on_connect`: which defaults an audio device takes when it connects.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum OnConnect {
        #[default]
        Playback = "playback",
        PlaybackAndRecording = "playback_and_recording",
        /// WirePlumber's own choice stands.
        Keep = "keep",
    }
}

reprisexdg::names! {
    /// `[drives] on_insert`: what a plugged-in drive does.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum OnInsert {
        #[default]
        Ask = "ask",
        Mount = "mount",
        Open = "open",
        Nothing = "nothing",
    }
}

pub const WORKSPACES_DEFAULT: usize = 4;

pub const WORKSPACES_MAX: usize = 16;

/// Desktop `n`'s name in `names` (`[workspaces] names`), "Desktop n+1" without one.
pub fn desktop_name(names: &[String], n: usize) -> String {
    match names.get(n).map(|s| s.trim()) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => tr!("desktop-unnamed", number = n + 1),
    }
}
