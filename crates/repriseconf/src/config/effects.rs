use super::read::within;
use reprisekit::interface::Interface;
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize};

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum SwitchStyle {
        #[default]
        None = "none",
        Slide = "slide",
        SlideVertical = "slide-vertical",
        Fade = "fade",
        Zoom = "zoom",
        Wipe = "wipe",
    }
}

pub const SWITCH_MS_MAX: u32 = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitchAnimation {
    pub style: SwitchStyle,
    pub ms: u32,
}

impl Default for SwitchAnimation {
    fn default() -> Self {
        SwitchAnimation { style: SwitchStyle::default(), ms: 200 }
    }
}

impl SwitchAnimation {
    pub fn enabled(&self) -> bool {
        self.style != SwitchStyle::None && self.ms > 0
    }
}

pub const EFFECTS_MS_MAX: u32 = 2000;

reprisexdg::names! {
    /// How a menu or the Start panel opens over `[metrics] menu_fade_ms`. Unless None, they fade
    /// out on close, and the tray flyout fades in and out.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum MenuAnimation {
        None = "none",
        #[default]
        Fade = "fade",
        /// It unrolls from the side facing what opened it.
        Slide = "slide",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectsConfig {
    pub window_animation: bool,
    #[serde(deserialize_with = "effect_ms")]
    pub window_open_ms: u32,
    #[serde(deserialize_with = "effect_ms")]
    pub window_close_ms: u32,
    #[serde(deserialize_with = "window_scale")]
    pub window_scale: f64,
    pub hover_fade: bool,
    #[serde(deserialize_with = "effect_ms")]
    pub hover_in_ms: u32,
    #[serde(deserialize_with = "effect_ms")]
    pub hover_out_ms: u32,
    pub taskbar_slide: bool,
    #[serde(deserialize_with = "effect_ms")]
    pub taskbar_hide_ms: u32,
    pub task_button_slide: bool,
    pub menu_animation: MenuAnimation,
    pub session_fade: bool,
    #[serde(deserialize_with = "effect_ms")]
    pub session_fade_in_ms: u32,
    #[serde(deserialize_with = "effect_ms")]
    pub session_fade_out_ms: u32,
    /// The greeter sets it from `[login] animation`.
    pub logon_animation: bool,
    pub peek_fade: bool,
    pub tooltip_fade: bool,
    pub preview_fade: bool,
    pub switcher_fade: bool,
    pub switcher_glide: bool,
    pub minimize_animation: bool,
    /// Every motion off or instant. `Config::parse` folds it into the keys above, so it is kept
    /// only for the motion no key times ([`EffectsConfig::motion_ms`]) and the settings portal.
    pub reduce_motion: bool,
}

fn effect_ms<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    within::<0, { EFFECTS_MS_MAX as i64 }, _, _>(d)
}

fn window_scale<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let s = f64::deserialize(d)?;
    if (0.8..=1.0).contains(&s) {
        return Ok(s);
    }
    Err(D::Error::custom(format_args!("must be 0.8 to 1.0, got {s}")))
}

impl EffectsConfig {
    pub fn default_for(interface: Interface) -> EffectsConfig {
        let glass = interface == Interface::Glass;
        EffectsConfig {
            window_animation: glass,
            window_open_ms: 250,
            window_close_ms: 200,
            window_scale: 0.95,
            hover_fade: glass,
            hover_in_ms: 120,
            hover_out_ms: 250,
            taskbar_slide: glass,
            taskbar_hide_ms: 200,
            task_button_slide: true,
            menu_animation: MenuAnimation::Fade,
            session_fade: true,
            session_fade_in_ms: 600,
            session_fade_out_ms: 400,
            logon_animation: true,
            peek_fade: true,
            tooltip_fade: true,
            preview_fade: true,
            switcher_fade: true,
            switcher_glide: true,
            minimize_animation: true,
            reduce_motion: false,
        }
    }

    /// Turns every `[effects]` motion key off: what `reduce_motion` does to them.
    pub fn hold_still(&mut self) {
        self.window_animation = false;
        self.hover_fade = false;
        self.taskbar_slide = false;
        self.taskbar_hide_ms = 0;
        self.task_button_slide = false;
        self.menu_animation = MenuAnimation::None;
        self.session_fade = false;
        self.logon_animation = false;
        self.peek_fade = false;
        self.tooltip_fade = false;
        self.preview_fade = false;
        self.minimize_animation = false;
        self.switcher_fade = false;
        self.switcher_glide = false;
    }

    /// `ms`, or 0 while `reduce_motion` is on: the time of a motion no key of its own times.
    pub fn motion_ms(&self, ms: u32) -> u32 {
        if self.reduce_motion { 0 } else { ms }
    }

    pub fn opens(&self) -> bool {
        self.window_animation && self.window_open_ms > 0
    }

    pub fn closes(&self) -> bool {
        self.window_animation && self.window_close_ms > 0
    }

    pub fn hover_ms(&self) -> (u32, u32) {
        if self.hover_fade { (self.hover_in_ms, self.hover_out_ms) } else { (0, 0) }
    }

    pub fn session_fade_ms(&self) -> (u32, u32) {
        if self.session_fade { (self.session_fade_in_ms, self.session_fade_out_ms) } else { (0, 0) }
    }
}
