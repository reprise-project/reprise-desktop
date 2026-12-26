use repriseconf::recording::Codec;
use repriseconf::remote::EncoderChoice;
use reprisekit::tr;

pub type Label = fn() -> String;

/// The value the config takes, then the text the combo shows for it.
pub type Choices = [(&'static str, Label)];

/// `choices! { "choices-modes-" "light" "dark" }`: each word's text is the message with the words'
/// prefix before it. In braces, which rustfmt leaves alone.
macro_rules! choices {
    ($prefix:literal $($word:literal)+) => {
        &[$(($word, || crate::i18n::STRINGS.tr(concat!($prefix, $word)))),+]
    };
}

pub const TASKBAR_BUTTONS: &Choices = choices! {
    "choices-taskbar-buttons-"
    "combine" "when_full" "never" "group"
};

/// What a title bar double click does.
pub const TITLE_DOUBLE_CLICKS: &Choices = choices! {
    "choices-title-double-clicks-"
    "maximize" "shade" "minimize" "none"
};

pub const STARTMENU_STYLES: &Choices = choices! {
    "choices-startmenu-styles-"
    "glass" "blue" "classic"
};

pub const STARTMENU_POWERS: &Choices = choices! {
    "choices-startmenu-powers-"
    "shut_down" "log_off" "lock" "restart"
};

pub const TASKBAR_POSITIONS: &Choices = choices! {
    "choices-taskbar-positions-"
    "bottom" "top" "left" "right"
};

/// What pressing a clickpad clicks.
pub const CLICK_METHODS: &Choices = choices! {
    "choices-click-methods-"
    "default" "areas" "clickfinger"
};

pub const GESTURE_FINGERS: &[(i64, Label)] =
    &[(3, || tr!("fingers", n = 3)), (4, || tr!("fingers", n = 4))];

/// A drop-down that edits part of `[keyboard] options`: each row an xkb option id ("" for none),
/// and an id prefix whose other ids it shows as themselves and replaces when a row is picked.
pub struct XkbPick {
    pub rows: &'static Choices,
    pub family: Option<&'static str>,
}

impl XkbPick {
    fn owns(&self, id: &str) -> bool {
        !id.is_empty()
            && (self.rows.iter().any(|(v, _)| *v == id)
                || self.family.is_some_and(|f| id.starts_with(f)))
    }

    pub fn get<'a>(&self, options: &'a str) -> &'a str {
        (options.split(',').map(str::trim)).find(|id| self.owns(id)).unwrap_or("")
    }

    /// `options` holding `id` in place of this drop-down's ids; every other id stays as it was.
    pub fn set(&self, options: &str, id: &str) -> String {
        if self.get(options) == id {
            return options.to_string();
        }
        let mut ids: Vec<&str> = (options.split(',').map(str::trim))
            .filter(|o| !o.is_empty() && !self.owns(o))
            .collect();
        if !id.is_empty() {
            ids.push(id);
        }
        ids.join(",")
    }
}

pub const COMPOSE_KEY: XkbPick = XkbPick {
    rows: &[
        ("", || tr!("choices-compose-key-none")),
        ("compose:ralt", || tr!("choices-compose-key-compose-ralt")),
        ("compose:rwin", || tr!("choices-compose-key-compose-rwin")),
        ("compose:menu", || tr!("choices-compose-key-compose-menu")),
        ("compose:rctrl", || tr!("choices-compose-key-compose-rctrl")),
        ("compose:caps", || tr!("choices-compose-key-compose-caps")),
        ("compose:lwin", || tr!("choices-compose-key-compose-lwin")),
        ("compose:prsc", || tr!("choices-compose-key-compose-prsc")),
        ("compose:sclk", || tr!("choices-compose-key-compose-sclk")),
        ("compose:paus", || tr!("choices-compose-key-compose-paus")),
        ("compose:ins", || tr!("choices-compose-key-compose-ins")),
    ],
    family: Some("compose:"),
};

pub const CAPS_LOCK: XkbPick = XkbPick {
    rows: &[
        ("", || tr!("choices-caps-lock-none")),
        ("ctrl:nocaps", || tr!("choices-caps-lock-ctrl-nocaps")),
        ("caps:escape", || tr!("choices-caps-lock-caps-escape")),
        ("caps:backspace", || tr!("choices-caps-lock-caps-backspace")),
        ("caps:none", || tr!("choices-caps-lock-caps-none")),
    ],
    family: None,
};

/// What flashes on the bell.
pub const VISUAL_BELLS: &Choices = choices! { "choices-visual-bells-" "none" "window" "screen" };

pub const SWITCHER_STYLES: &Choices = choices! { "choices-switcher-styles-" "icons" "thumbnails" };

pub const SWITCHER_SIZES: &Choices = choices! {
    "choices-switcher-sizes-"
    "small" "medium" "large" "huge"
};

pub const HOT_CORNERS: &Choices = choices! {
    "choices-hot-corners-"
    "none" "top-left" "top-right" "bottom-left" "bottom-right"
};

pub const SWITCH_ANIMATIONS: &Choices = &[
    ("none", || tr!("choices-menu-animations-none")),
    ("slide", || tr!("choices-menu-animations-slide")),
    ("slide-vertical", || tr!("choices-switch-animations-slide-vertical")),
    ("fade", || tr!("choices-menu-animations-fade")),
    ("zoom", || tr!("choices-switch-animations-zoom")),
    ("wipe", || tr!("choices-switch-animations-wipe")),
];

/// What the lock shows of the media playing.
pub const LOCK_MEDIA: &Choices = choices! { "choices-lock-media-" "title" "controls" "off" };

/// How menus open.
pub const MENU_ANIMATIONS: &Choices = choices! { "choices-menu-animations-" "fade" "slide" "none" };

pub const PAGER_MARKS: &Choices = choices! { "choices-pager-marks-" "light" "tile" };

pub const TEXT_SIZES: &[(i64, Label)] = &[
    (100, || tr!("percent", n = 100)),
    (125, || tr!("percent", n = 125)),
    (150, || tr!("percent", n = 150)),
    (175, || tr!("percent", n = 175)),
    (200, || tr!("percent", n = 200)),
];

pub const CURSOR_SIZES: &[(i64, Label)] = &[
    (0, || tr!("choices-cursor-sizes-0")),
    (24, || tr!("px", n = 24)),
    (32, || tr!("px", n = 32)),
    (48, || tr!("px", n = 48)),
    (64, || tr!("px", n = 64)),
    (96, || tr!("px", n = 96)),
];

pub use repriseconf::config::{TOOLKIT_AUTO, TOOLKIT_REPRISE};

pub fn reprise_toolkit_row() -> String {
    tr!("choices-reprise-toolkit-row")
}

/// The Qt platform theme plugins a desktop Linux ships; any other name shows as itself.
pub const QT_PLATFORM_THEMES: &Choices = &[
    (TOOLKIT_AUTO, || tr!("choices-qt-platform-themes-toolkit-auto")),
    (TOOLKIT_REPRISE, reprise_toolkit_row),
    ("xdgdesktopportal", || tr!("choices-qt-platform-themes-xdgdesktopportal")),
    ("qt6ct", || tr!("choices-qt-platform-themes-qt6ct")),
    ("qt5ct", || tr!("choices-qt-platform-themes-qt5ct")),
    ("kde", || tr!("choices-qt-platform-themes-kde")),
    ("gtk3", || tr!("choices-qt-platform-themes-gtk3")),
];

/// How GTK and the browsers smooth their text; [`SUBPIXELS`] is Reprise's own.
pub const FONT_SMOOTHINGS: &Choices = choices! {
    "choices-font-smoothings-"
    "grayscale" "subpixel" "none"
};

pub const SUBPIXELS: &Choices = choices! { "choices-subpixels-" "off" "auto" "rgb" "bgr" };

pub const CONTRASTS: &Choices = choices! { "choices-contrasts-" "off" "mild" "strong" };

/// `[appearance] mode`, in `AppearanceMode::ALL`'s order.
pub const MODES: &Choices = choices! { "choices-modes-" "light" "dark" "night" "hours" };

pub const GLASS_MATERIALS: &Choices = choices! {
    "choices-glass-materials-"
    "frosted" "smoked" "molten"
};

/// `[glass] notification_style`, the values of `reprisekit::style::SheetShape::name`.
pub const GLASS_NOTIFY_STYLES: &Choices = choices! {
    "choices-glass-notify-styles-"
    "lozenge" "halo" "droplet"
};

pub const GLASS_FRAMES: &Choices = choices! { "choices-glass-frames-" "rounded" "square" };

pub const GLASS_STYLES: &Choices = choices! { "choices-glass-styles-" "glass" "onyx" };

pub const INTERFACES: &Choices = choices! { "choices-interfaces-" "classic" "blue" "glass" };

pub const WALLPAPER_MODES: &Choices = choices! { "choices-wallpaper-modes-" "picture" "slideshow" };

pub const REMOTE_QUALITIES: &Choices = choices! {
    "choices-remote-qualities-"
    "speed" "balanced" "sharp"
};

/// The [`REMOTE_QUALITIES`] row `v` names; a name the server does not know reads as its default.
pub fn remote_quality_row(v: &str) -> usize {
    let row = |name: &str| REMOTE_QUALITIES.iter().position(|(q, _)| *q == name);
    row(v)
        .or_else(|| row(repriseconf::remote::RemoteDesktop::default().quality.name()))
        .unwrap_or_default()
}

/// The Remote Desktop video encoders; the server greys those that do not work there.
pub const REMOTE_ENCODERS: &Choices = choices! {
    "choices-remote-encoders-"
    "auto" "vaapi" "nvenc" "vulkan" "software" "none"
};

/// The screen recording encoders: Remote Desktop's, less its RemoteFX row.
pub const ENCODERS: &Choices = REMOTE_ENCODERS.split_at(5).0;

/// The [`ENCODERS`] row for the CPU encoder of `[recording] codec` = `codec`.
pub fn software_row(codec: &str) -> String {
    let codec = Codec::named(codec).unwrap_or(Codec::H264);
    tr!("choices-software-row", codec = codec.software_name())
}

/// What codes `codec`: `using`, and the `chosen` one it stands in for.
pub fn encoder_text(using: EncoderChoice, chosen: EncoderChoice, codec: Codec) -> String {
    let encoder = match using {
        EncoderChoice::Software => tr!("choices-encoder-software", codec = codec.label()),
        _ => using.label(codec).unwrap_or_default().to_string(),
    };
    let missing = match chosen {
        _ if chosen == using => return encoder,
        EncoderChoice::Auto | EncoderChoice::None => return encoder,
        EncoderChoice::Vaapi => "VA-API",
        EncoderChoice::Nvenc => "NVENC",
        EncoderChoice::Vulkan => "Vulkan",
        EncoderChoice::Software => codec.software_name(),
    };
    tr!("choices-encoder-stand-in", encoder = encoder, chosen = missing)
}

pub const SHOT_FORMATS: &Choices = choices! { "choices-shot-formats-" "png" "jpg" "jxl" };

pub const PNG_COMPRESSIONS: &Choices = choices! {
    "choices-png-compressions-"
    "fast" "default" "best"
};

pub const VIDEO_CODECS: &Choices = choices! { "choices-video-codecs-" "h264" "h265" "av1" };

pub const RATE_MODES: &Choices = choices! { "choices-rate-modes-" "quality" "average" "constant" };

/// `[recording] frame_rate`'s rows; 0 is the screen's refresh rate.
pub const RECORD_FRAME_RATES: &[(i64, Label)] = &[
    (0, || tr!("choices-record-frame-rates-0")),
    (60, || tr!("frames-per-second", n = 60)),
    (30, || tr!("frames-per-second", n = 30)),
    (24, || tr!("frames-per-second", n = 24)),
    (15, || tr!("frames-per-second", n = 15)),
];

pub const AUDIO_CODECS: &Choices = choices! { "choices-audio-codecs-" "aac" "opus" "flac" };

pub const FRAME_RATES: &[(i64, Label)] = &[
    (30, || tr!("frames-per-second", n = 30)),
    (60, || tr!("frames-per-second", n = 60)),
    (120, || tr!("frames-per-second", n = 120)),
    (144, || tr!("frames-per-second", n = 144)),
];

/// Seconds the Remote Desktop lock waits when the last viewer's screen went.
pub const LOCK_GRACES: &[(i64, Label)] = &[
    (0, || tr!("choices-lock-graces-0")),
    (5, || tr!("seconds", n = 5)),
    (10, || tr!("seconds", n = 10)),
    (30, || tr!("seconds", n = 30)),
];

pub const SLIDE_INTERVALS: &[(i64, Label)] = &[
    (1, || tr!("choices-slide-intervals-1")),
    (5, || tr!("minutes", n = 5)),
    (10, || tr!("minutes", n = 10)),
    (30, || tr!("minutes", n = 30)),
    (60, || tr!("choices-slide-intervals-60")),
    (360, || tr!("choices-slide-intervals-360")),
    (1440, || tr!("choices-slide-intervals-1440")),
];

pub const POSITIONS: &Choices = choices! {
    "choices-positions-"
    "fill" "fit" "stretch" "tile" "center" "span"
};

pub const WATER_STYLES: &Choices = choices! {
    "choices-water-styles-"
    "calm" "lively" "rain" "ink" "glow" "sparks" "neon"
};

/// The row order is the contract: the second row is `[folders] hide_extensions` on, and the values
/// go unread.
pub const EXTENSION_CHOICES: &Choices = choices! { "choices-extensions-" "show" "hide" };

/// Default Programs' plugged-in drive combo.
pub const DRIVE_INSERTS: &Choices = choices! {
    "choices-drive-inserts-"
    "ask" "mount" "open" "nothing"
};

/// Default Programs' script opening combo.
pub const SCRIPT_OPENS: &Choices = choices! { "choices-script-opens-" "run" "terminal" };

/// Default Programs' script combo.
pub const SCRIPT_ENDS: &Choices = choices! { "choices-script-ends-" "stay" "close" };

pub const RECYCLE_BIN: &str = "recycle-bin";

/// An untick drops `name`, a tick adds it at the end, and the Recycle Bin goes back at the end when
/// it is missing. Every other name, known or not, keeps its place.
pub fn system_icons_with(icons: &[String], name: &str, on: bool) -> Vec<String> {
    let mut out: Vec<String> = icons.iter().filter(|i| on || *i != name).cloned().collect();
    if on && !out.iter().any(|i| i == name) {
        out.push(name.to_string());
    }
    if !out.iter().any(|i| i == RECYCLE_BIN) {
        out.push(RECYCLE_BIN.to_string());
    }
    out
}

/// The swatch `v` names or whose colour it spells; None for any other colour.
pub fn glass_swatch(v: &str) -> Option<&'static str> {
    reprisekit::glass::swatch(v)
        .or_else(|| reprisekit::theme::Color::parse(v))
        .and_then(reprisekit::glass::swatch_name)
}

pub const DESKTOPS_DEFAULT: i64 = repriseconf::config::WORKSPACES_DEFAULT as i64;

pub const DESKTOPS_MAX: i64 = repriseconf::config::WORKSPACES_MAX as i64;

pub const DIM_INACTIVE_MAX: i64 = repriseconf::config::DIM_INACTIVE_MAX as i64;

pub const HIDDEN_FRAME_RATE_MAX: i64 = repriseconf::config::HIDDEN_FRAME_RATE_MAX as i64;

pub const ATTENTION_FLASH_MAX: i64 = repriseconf::config::ATTENTION_FLASH_MAX as i64;

pub const SNAP_DISTANCE_MAX: i64 = repriseconf::config::SNAP_DISTANCE_MAX as i64;

pub const SWITCH_MS_MAX: i64 = repriseconf::config::SWITCH_MS_MAX as i64;

pub const EFFECTS_MS_MAX: i64 = repriseconf::config::EFFECTS_MS_MAX as i64;

pub const PREVIEW_FPS_MAX: i64 = repriseconf::config::PREVIEW_FPS_MAX as i64;
