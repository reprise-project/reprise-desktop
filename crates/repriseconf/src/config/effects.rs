use reprisekit::interface::Interface;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitchStyle {
    #[default]
    None,
    Slide,
    SlideVertical,
    Fade,
    Zoom,
    Wipe,
}

impl SwitchStyle {
    pub const ALL: [SwitchStyle; 6] = [
        SwitchStyle::None,
        SwitchStyle::Slide,
        SwitchStyle::SlideVertical,
        SwitchStyle::Fade,
        SwitchStyle::Zoom,
        SwitchStyle::Wipe,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SwitchStyle::None => "none",
            SwitchStyle::Slide => "slide",
            SwitchStyle::SlideVertical => "slide-vertical",
            SwitchStyle::Fade => "fade",
            SwitchStyle::Zoom => "zoom",
            SwitchStyle::Wipe => "wipe",
        }
    }

    pub fn from_name(s: &str) -> Option<SwitchStyle> {
        SwitchStyle::ALL.into_iter().find(|v| v.name() == s)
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
        SwitchAnimation {
            style: SwitchStyle::default(),
            ms: 200,
        }
    }
}

impl SwitchAnimation {
    pub fn enabled(&self) -> bool {
        self.style != SwitchStyle::None && self.ms > 0
    }
}

pub const EFFECTS_MS_MAX: u32 = 2000;

/// How a menu or the Start panel opens over `[metrics] menu_fade_ms`. Unless None, they fade out
/// on close, and the tray flyout fades in and out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuAnimation {
    None,
    #[default]
    Fade,
    /// It unrolls from the side facing what opened it.
    Slide,
}

impl MenuAnimation {
    pub const ALL: [MenuAnimation; 3] = [
        MenuAnimation::None,
        MenuAnimation::Fade,
        MenuAnimation::Slide,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MenuAnimation::None => "none",
            MenuAnimation::Fade => "fade",
            MenuAnimation::Slide => "slide",
        }
    }

    pub fn from_name(s: &str) -> Option<MenuAnimation> {
        MenuAnimation::ALL.into_iter().find(|v| v.name() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectsConfig {
    pub window_animation: bool,
    pub window_open_ms: u32,
    pub window_close_ms: u32,
    pub window_scale: f64,
    pub hover_fade: bool,
    pub hover_in_ms: u32,
    pub hover_out_ms: u32,
    pub taskbar_slide: bool,
    pub taskbar_hide_ms: u32,
    /// Task buttons coming and going fade while the others slide, under every interface.
    pub task_button_slide: bool,
    /// The same under every interface.
    pub menu_animation: MenuAnimation,
    /// On under every interface, unlike the switches above.
    pub session_fade: bool,
    pub session_fade_in_ms: u32,
    pub session_fade_out_ms: u32,
    /// The lock screen's transitions and busy ring, on under every interface; Classic has none.
    /// The greeter sets it from `[login] animation`.
    pub logon_animation: bool,
    /// Windows fade into and out of a peek's form; on under every interface.
    pub peek_fade: bool,
    /// Tooltips and balloon tips fade in and out; on under every interface.
    pub tooltip_fade: bool,
    /// The task button's preview panel fades in and out and glides between buttons; on under
    /// every interface.
    pub preview_fade: bool,
    /// The Alt+Tab panel fades in as it opens and out as it closes; on under every interface.
    pub switcher_fade: bool,
    /// The Alt+Tab selection glides between entries and the title cross-fades; on under every
    /// interface.
    pub switcher_glide: bool,
    /// Windows shrink into their task button as they minimize and grow back out as they restore;
    /// on under every interface.
    pub minimize_animation: bool,
    /// Every motion off or instant. `Config::parse` folds it into the keys above, so it is kept
    /// only for the motion no key times ([`EffectsConfig::motion_ms`]) and the settings portal.
    pub reduce_motion: bool,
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

    /// (in, out): both 0, instant, while `hover_fade` is off.
    pub fn hover_ms(&self) -> (u32, u32) {
        if self.hover_fade {
            (self.hover_in_ms, self.hover_out_ms)
        } else {
            (0, 0)
        }
    }

    /// (in, out) of the screen's fade at session start and end: both 0 while
    /// `session_fade` is off.
    pub fn session_fade_ms(&self) -> (u32, u32) {
        if self.session_fade {
            (self.session_fade_in_ms, self.session_fade_out_ms)
        } else {
            (0, 0)
        }
    }
}
