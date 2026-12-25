use super::read::{one_of, seconds_as_ms, within};
use reprisekit::glass::contrast::Contrast;
use reprisekit::interface::Interface;
use serde::{Deserialize, Deserializer};

#[derive(Clone, Debug, PartialEq)]
pub struct NightLightConfig {
    pub enabled: bool,
    pub temperature: u32,
    pub schedule: NightSchedule,
    /// Minutes after local midnight.
    pub from: u32,
    pub to: u32,
    /// (latitude, longitude): degrees north and east.
    pub location: Option<(f64, f64)>,
}

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum NightSchedule {
        Sun = "sun",
        Fixed = "fixed",
    }
}

impl Default for NightLightConfig {
    fn default() -> Self {
        NightLightConfig {
            enabled: false,
            temperature: 4000,
            schedule: NightSchedule::Sun,
            from: 21 * 60,
            to: 7 * 60,
            location: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AccessibilityConfig {
    pub color_filter: reprisekit::colorfilter::Filter,
    #[serde(deserialize_with = "within::<0, 100, _, _>")]
    pub color_filter_intensity: u8,
    pub magnifier_follow: Follow,
    pub sticky_keys: bool,
    pub sticky_lock: bool,
    pub sticky_two_keys_off: bool,
    pub slow_keys: bool,
    /// Milliseconds; the file gives seconds.
    #[serde(deserialize_with = "seconds_as_ms::<300, 2000, _>")]
    pub slow_keys_delay: u32,
    pub bounce_keys: bool,
    /// Milliseconds; the file gives seconds.
    #[serde(deserialize_with = "seconds_as_ms::<100, 2000, _>")]
    pub bounce_keys_delay: u32,
    pub shortcuts: bool,
    pub high_contrast_shortcut: bool,
    /// The High Contrast scheme the shortcut turns on: the last one it turned off.
    pub high_contrast_scheme: Option<Contrast>,
    /// The interface and `color_scheme` the shortcut put High Contrast over, which it puts back;
    /// the scheme means nothing without the interface.
    pub high_contrast_restore: Option<Interface>,
    pub high_contrast_restore_scheme: Option<String>,
    pub mouse_keys: bool,
    #[serde(deserialize_with = "within::<50, 2000, _, _>")]
    pub mouse_keys_speed: u32,
    /// Milliseconds; the file gives seconds.
    #[serde(deserialize_with = "seconds_as_ms::<0, 5000, _>")]
    pub mouse_keys_acceleration: u32,
    pub mouse_keys_num_lock: bool,
    #[serde(deserialize_with = "text_size")]
    pub text_size: u32,
    pub visual_bell: VisualBell,
    pub locate_pointer: bool,
}

impl Default for AccessibilityConfig {
    fn default() -> Self {
        AccessibilityConfig {
            color_filter: reprisekit::colorfilter::Filter::None,
            color_filter_intensity: 100,
            magnifier_follow: Follow::default(),
            sticky_keys: false,
            sticky_lock: true,
            sticky_two_keys_off: true,
            slow_keys: false,
            slow_keys_delay: 1000,
            bounce_keys: false,
            bounce_keys_delay: 500,
            shortcuts: true,
            high_contrast_shortcut: true,
            high_contrast_scheme: None,
            high_contrast_restore: None,
            high_contrast_restore_scheme: None,
            mouse_keys: false,
            mouse_keys_speed: 400,
            mouse_keys_acceleration: 1000,
            mouse_keys_num_lock: true,
            text_size: 100,
            visual_bell: VisualBell::None,
            locate_pointer: false,
        }
    }
}

impl AccessibilityConfig {
    pub fn text_factor(&self) -> f64 {
        self.text_size as f64 / 100.0
    }
}

fn text_size<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    one_of(d, &TEXT_SIZES)
}

pub const TEXT_SIZES: [u32; 5] = [100, 125, 150, 175, 200];

pub const NIGHT_KELVIN: std::ops::RangeInclusive<u32> = 1000..=6500;

pub fn parse_hhmm(s: &str) -> Option<u32> {
    let (h, m) = s.split_once(':')?;
    let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    if !(1..=2).contains(&h.len()) || m.len() != 2 || !digits(h) || !digits(m) {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

reprisexdg::names! {
    /// What the magnifier's view follows: `[accessibility] magnifier_follow`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum Follow {
        Pointer = "pointer",
        #[default]
        PointerAndFocus = "pointer+focus",
    }
}

impl Follow {
    pub fn focus(self) -> bool {
        self == Follow::PointerAndFocus
    }
}

reprisexdg::names! {
    /// What flashes when a program rings the bell: `[accessibility] visual_bell`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum VisualBell {
        #[default]
        None = "none",
        Window = "window",
        Screen = "screen",
    }
}
