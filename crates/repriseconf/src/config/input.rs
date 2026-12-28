use super::read::{unless_empty, within};
use serde::{Deserialize, Deserializer};

/// `[keyboard] repeat_rate`'s highest value, in keys a second.
pub const REPEAT_RATE_MAX: i32 = 255;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KeyboardConfig {
    pub model: String,
    pub layout: String,
    pub variant: String,
    pub options: String,
    #[serde(deserialize_with = "within::<0, { REPEAT_RATE_MAX as i64 }, _, _>")]
    pub repeat_rate: i32,
    #[serde(deserialize_with = "within::<0, { i32::MAX as i64 }, _, _>")]
    pub repeat_delay: i32,
    pub layout_per_window: bool,
    /// How a session starts; a change waits for the next one.
    pub num_lock: bool,
}

impl Default for KeyboardConfig {
    fn default() -> Self {
        KeyboardConfig {
            model: String::new(),
            layout: String::new(),
            variant: String::new(),
            options: String::new(),
            repeat_rate: 25,
            repeat_delay: 600,
            layout_per_window: false,
            num_lock: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PointerConfig {
    pub speed: f64,
    pub acceleration: bool,
    pub natural_scroll: bool,
    /// What a scroll is multiplied by before programs see it, [`PointerConfig::SCROLL_SPEED`].
    pub scroll_speed: f64,
    pub middle_emulation: bool,
    pub left_handed: bool,
}

impl PointerConfig {
    pub const SCROLL_SPEED: std::ops::RangeInclusive<f64> = 0.1..=10.0;
}

impl Default for PointerConfig {
    fn default() -> Self {
        PointerConfig {
            speed: 0.0,
            acceleration: true,
            natural_scroll: false,
            scroll_speed: 1.0,
            middle_emulation: false,
            left_handed: false,
        }
    }
}

reprisexdg::names! {
    /// `[touchpad] click_method`: what a press on a clickpad clicks.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum ClickMethod {
        /// The pad's own default.
        #[default]
        Default = "default",
        Areas = "areas",
        Clickfinger = "clickfinger",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TouchpadConfig {
    pub pointer: PointerConfig,
    pub enabled: bool,
    pub disable_with_mouse: bool,
    pub click_method: ClickMethod,
    pub tap_to_click: bool,
    pub two_finger_scroll: bool,
    pub two_finger_tap_right_click: bool,
    pub disable_while_typing: bool,
}

impl Default for TouchpadConfig {
    fn default() -> Self {
        TouchpadConfig {
            pointer: PointerConfig::default(),
            enabled: true,
            disable_with_mouse: false,
            click_method: ClickMethod::Default,
            tap_to_click: true,
            two_finger_scroll: true,
            two_finger_tap_right_click: true,
            disable_while_typing: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TouchscreenConfig {
    #[serde(deserialize_with = "unless_empty")]
    pub output: Option<String>,
}

/// A `[[touchscreens]]` entry: the first whose `name` matches a touchscreen maps it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TouchscreenEntry {
    /// A glob over the touchscreen's device name; `*` when left out.
    #[serde(default = "any_device")]
    pub name: String,
    #[serde(default, deserialize_with = "unless_empty")]
    pub output: Option<String>,
}

pub fn find_touchscreen<'a>(
    list: &'a [TouchscreenEntry],
    name: &str,
) -> Option<&'a TouchscreenEntry> {
    list.iter().find(|t| reprisekit::glob::whole(&t.name, name))
}

/// A `[[tablets]]` entry: the first whose `name` matches a tablet maps it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabletConfig {
    /// A glob over the tablet's device name; `*` when left out.
    #[serde(default = "any_device")]
    pub name: String,
    #[serde(default, deserialize_with = "unless_empty")]
    pub output: Option<String>,
    /// Map the tablet to the largest rect of its own shape inside the area, centred.
    #[serde(default)]
    pub keep_aspect: bool,
}

fn any_device() -> String {
    "*".into()
}

pub fn find_tablet<'a>(list: &'a [TabletConfig], name: &str) -> Option<&'a TabletConfig> {
    list.iter().find(|t| reprisekit::glob::whole(&t.name, name))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShortcutOverlay {
    pub enabled: bool,
    #[serde(deserialize_with = "overlay_delay")]
    pub delay_ms: u32,
}

fn overlay_delay<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    const LO: i64 = *ShortcutOverlay::DELAY_MS.start() as i64;
    const HI: i64 = *ShortcutOverlay::DELAY_MS.end() as i64;
    within::<LO, HI, _, _>(d)
}

impl ShortcutOverlay {
    pub const DELAY_MS: std::ops::RangeInclusive<u32> = 200..=5000;
}

impl Default for ShortcutOverlay {
    fn default() -> Self {
        ShortcutOverlay { enabled: true, delay_ms: 1000 }
    }
}
