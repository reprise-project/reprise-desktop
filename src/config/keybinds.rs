use crate::keys::{MOD_ALT, MOD_CTRL, MOD_LOGO, MOD_SHIFT};
use repriseconf::config::file::FileGlobalShortcut;
use repriseconf::keybind::{DESKTOP_CARRY_ITEMS, DESKTOP_ITEMS, TASKBAR_ITEMS};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Spawn(String),
    /// An argument vector run with no shell (a Quick Launch application entry, `reprisefs::apps::launch_argv`),
    /// or the entry's refusal, the desktop entry id it came from and its `Path=` folder.
    Exec {
        argv: Result<Vec<std::ffi::OsString>, reprisefs::apps::ExecRefused>,
        app: reprisefs::apps::DesktopId,
        dir: Option<std::path::PathBuf>,
    },
    /// A trusted launcher's entry (a Quick Launch copy of one), run as the plan built from it at
    /// each launch, off the loop (`State::launch_launcher`).
    LaunchFile(Box<reprisefs::apps::AppEntry>),
    Terminal,
    /// Open Explorer on the home folder.
    Explorer,
    /// Open Reprise Settings.
    Settings,
    Close,
    Cycle,
    /// The switcher over the focused window's app's windows alone.
    CycleApp,
    Flip,
    Exit,
    Maximize,
    Minimize,
    Lock,
    StartMenu,
    Run,
    LogOff,
    TurnOff,
    WindowMenu,
    ShowDesktop,
    /// Minimize the other windows on the focused window's output, or bring them back, as a
    /// shake of its title bar does (`shakeview::key`).
    MinimizeOthers,
    /// Minimize every shown task window, as the first press of Show Desktop does.
    MinimizeAll,
    /// Bring back the windows the last Minimize all or Show Desktop on this desktop minimized.
    RestoreMinimized,
    /// Look through every window while the bind is held (`peek::key_down`).
    PeekDesktop,
    /// Task button `n` (from 0) of the row on the pointer's output, as a click on it.
    TaskItem(usize),
    /// Hide or show the focused window's border and caption; it keeps its outer rect.
    ToggleFrame,
    AlwaysOnTop,
    /// Open or close the focused window's mini view.
    MiniView,
    Center,
    Tab(bool),
    Desktop(crate::desktops::Step),
    CarryToDesktop(crate::desktops::Step),
    AllDesktops,
    DoNotDisturb,
    /// Open or close the notification history on the newest notification that can be answered.
    Notifications,
    NightLight,
    Snap(crate::snap::Dir),
    /// Carry the focused window to the screen that way.
    MoveToOutput(crate::snap::Dir),
    SnapLayouts,
    DisplaySwitcher,
    Zoom(crate::magnifier::ZoomStep),
    ColorFilter,
    ScreenReader,
    Launcher,
    TaskManager,
    /// The security page: Lock, Switch User, Log Off, Change a password and Task Manager.
    Security,
    Overview,
    FocusTaskbar,
    FocusTray,
    ClipboardHistory,
    EmojiPicker,
    NextLayout,
    Screenshot,
    ScreenshotWindow,
    ScreenshotRegion,
    ScreenshotContent,
    RecordScreen,
    RecordRegion,
    ColorPicker,
    VolumeUp,
    VolumeDown,
    Mute,
    MicMute,
    BrightnessUp,
    BrightnessDown,
    KbdBrightnessUp,
    KbdBrightnessDown,
    PlayPause,
    Next,
    Prev,
    Stop,
    Wifi,
    /// Turn the touchpad on (true) or off (false), or flip it (None).
    Touchpad(Option<bool>),
    Airplane,
    /// Turn `[display] auto_rotate` off (locked) or back on.
    RotationLock,
}

impl Action {
    /// The config name of a compositor action (the inverse of `from_parts`);
    /// None for `Spawn` and `Exec`, which are commands, not names.
    pub fn name(&self) -> Option<&'static str> {
        match self {
            Action::TaskItem(n) => TASKBAR_ITEMS.get(*n).copied(),
            Action::Desktop(crate::desktops::Step::To(n)) => DESKTOP_ITEMS.get(*n).copied(),
            Action::CarryToDesktop(crate::desktops::Step::To(n)) => {
                DESKTOP_CARRY_ITEMS.get(*n).copied()
            }
            a => NAMED_ACTIONS.iter().find(|(_, b)| b == a).map(|(n, _)| *n),
        }
    }

    /// What a launcher file for this action holds: the command of a
    /// `Spawn`, else the action's name. None for an `Exec` or a
    /// `LaunchFile`, which only a launcher file already holds.
    pub fn launch(&self) -> Option<reprisefs::apps::Launch<'_>> {
        Some(match self {
            Action::Spawn(cmd) => reprisefs::apps::Launch::Exec(cmd),
            Action::Exec { .. } | Action::LaunchFile(_) => return None,
            a => reprisefs::apps::Launch::Action(a.name().unwrap_or_default()),
        })
    }

    /// The command that starts the program this action opens, `terminal` being the configured
    /// terminal's: a pinned action's slot takes that program's windows. None for the rest.
    pub fn program_command<'a>(&self, terminal: &'a str) -> Option<&'a str> {
        match self {
            Action::Terminal => Some(terminal),
            Action::Explorer => Some("reprise-explorer"),
            Action::Settings => Some("reprise-settings"),
            _ => None,
        }
    }

    pub fn from_parts(action: &str, command: Option<&str>) -> Result<Action, String> {
        if action == "spawn" {
            return Ok(Action::Spawn(
                command.ok_or("spawn needs a command")?.to_string(),
            ));
        }
        let action = repriseconf::keybind::current_name(action);
        if let Some((_, a)) = NAMED_ACTIONS.iter().find(|(n, _)| *n == action) {
            return Ok(a.clone());
        }
        let at = |names: &[&str]| names.iter().position(|n| *n == action);
        if let Some(n) = at(&TASKBAR_ITEMS) {
            Ok(Action::TaskItem(n))
        } else if let Some(n) = at(&DESKTOP_ITEMS) {
            Ok(Action::Desktop(crate::desktops::Step::To(n)))
        } else if let Some(n) = at(&DESKTOP_CARRY_ITEMS) {
            Ok(Action::CarryToDesktop(crate::desktops::Step::To(n)))
        } else {
            Err(format!("unknown action {action:?}"))
        }
    }
}

/// Every action a fixed config name stands for, with the name; the numbered ones take theirs
/// from `TASKBAR_ITEMS`, `DESKTOP_ITEMS` and `DESKTOP_CARRY_ITEMS`.
pub(crate) const NAMED_ACTIONS: &[(&str, Action)] = &[
    ("terminal", Action::Terminal),
    ("explorer", Action::Explorer),
    ("settings", Action::Settings),
    ("close", Action::Close),
    ("cycle", Action::Cycle),
    ("cycle-app", Action::CycleApp),
    ("flip", Action::Flip),
    ("exit", Action::Exit),
    ("maximize", Action::Maximize),
    ("minimize", Action::Minimize),
    ("lock", Action::Lock),
    ("startmenu", Action::StartMenu),
    ("run", Action::Run),
    ("logoff", Action::LogOff),
    ("turnoff", Action::TurnOff),
    ("windowmenu", Action::WindowMenu),
    (
        reprisefs::quicklaunch::SHOW_DESKTOP_ACTION,
        Action::ShowDesktop,
    ),
    ("minimize-others", Action::MinimizeOthers),
    ("minimize-all", Action::MinimizeAll),
    ("restore-minimized", Action::RestoreMinimized),
    ("peek-desktop", Action::PeekDesktop),
    ("toggleframe", Action::ToggleFrame),
    ("alwaysontop", Action::AlwaysOnTop),
    ("mini-view", Action::MiniView),
    ("center", Action::Center),
    ("tab-next", Action::Tab(false)),
    ("tab-prev", Action::Tab(true)),
    ("desktop-prev", Action::Desktop(crate::desktops::Step::Prev)),
    ("desktop-next", Action::Desktop(crate::desktops::Step::Next)),
    (
        "desktop-carry-prev",
        Action::CarryToDesktop(crate::desktops::Step::Prev),
    ),
    (
        "desktop-carry-next",
        Action::CarryToDesktop(crate::desktops::Step::Next),
    ),
    ("all-desktops", Action::AllDesktops),
    ("do-not-disturb", Action::DoNotDisturb),
    ("notifications", Action::Notifications),
    ("night-light", Action::NightLight),
    ("snap-left", Action::Snap(crate::snap::Dir::Left)),
    ("snap-right", Action::Snap(crate::snap::Dir::Right)),
    ("snap-up", Action::Snap(crate::snap::Dir::Up)),
    ("snap-down", Action::Snap(crate::snap::Dir::Down)),
    ("snap-layouts", Action::SnapLayouts),
    (
        "move-output-left",
        Action::MoveToOutput(crate::snap::Dir::Left),
    ),
    (
        "move-output-right",
        Action::MoveToOutput(crate::snap::Dir::Right),
    ),
    ("move-output-up", Action::MoveToOutput(crate::snap::Dir::Up)),
    (
        "move-output-down",
        Action::MoveToOutput(crate::snap::Dir::Down),
    ),
    ("display-switcher", Action::DisplaySwitcher),
    ("zoom-in", Action::Zoom(crate::magnifier::ZoomStep::In)),
    ("zoom-out", Action::Zoom(crate::magnifier::ZoomStep::Out)),
    (
        "zoom-reset",
        Action::Zoom(crate::magnifier::ZoomStep::Reset),
    ),
    ("color-filter", Action::ColorFilter),
    ("screen-reader", Action::ScreenReader),
    ("launcher", Action::Launcher),
    ("task-manager", Action::TaskManager),
    ("security", Action::Security),
    ("overview", Action::Overview),
    ("focus-taskbar", Action::FocusTaskbar),
    ("focus-tray", Action::FocusTray),
    ("clipboard-history", Action::ClipboardHistory),
    ("emoji-picker", Action::EmojiPicker),
    ("next-layout", Action::NextLayout),
    ("screenshot", Action::Screenshot),
    ("screenshot-window", Action::ScreenshotWindow),
    ("screenshot-region", Action::ScreenshotRegion),
    ("screenshot-content", Action::ScreenshotContent),
    ("record-screen", Action::RecordScreen),
    ("record-region", Action::RecordRegion),
    ("color-picker", Action::ColorPicker),
    ("volume-up", Action::VolumeUp),
    ("volume-down", Action::VolumeDown),
    ("mute", Action::Mute),
    ("mic-mute", Action::MicMute),
    ("brightness-up", Action::BrightnessUp),
    ("brightness-down", Action::BrightnessDown),
    ("kbd-brightness-up", Action::KbdBrightnessUp),
    ("kbd-brightness-down", Action::KbdBrightnessDown),
    ("play-pause", Action::PlayPause),
    ("next", Action::Next),
    ("prev", Action::Prev),
    ("stop", Action::Stop),
    ("wifi", Action::Wifi),
    ("touchpad", Action::Touchpad(None)),
    ("touchpad-on", Action::Touchpad(Some(true))),
    ("touchpad-off", Action::Touchpad(Some(false))),
    ("airplane-mode", Action::Airplane),
    ("rotation-lock", Action::RotationLock),
];

/// What a bind fires on: a key by its lower-case keysym, or a mouse trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Key(u32),
    Mouse(repriseconf::keybind::Mouse),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keybind {
    pub mods: u32,
    pub trigger: Trigger,
    pub action: Action,
}

/// One `[[global_shortcuts]]` entry bound through the portal (reprise-portal
/// writes these; Settings edits them). `chord` is None when `keys` is empty,
/// unparsable or modifier-only; the entry stays and takes no key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalShortcut {
    pub app: String,
    pub id: String,
    pub description: String,
    pub keys: String,
    pub chord: Option<(u32, u32)>,
}

impl Keybind {
    /// The keysym a key bind fires on; None for a mouse bind.
    pub fn key(&self) -> Option<u32> {
        match self.trigger {
            Trigger::Key(sym) => Some(sym),
            Trigger::Mouse(_) => None,
        }
    }

    /// Whether this is the key bind `mods` and `sym` press.
    pub fn on_key(&self, mods: u32, sym: u32) -> bool {
        self.mods == mods && self.trigger == Trigger::Key(sym)
    }

    /// A modifier-only chord ("Shift+Alt_L") fires on release via `keyroute::ChordState`.
    pub fn is_chord(&self) -> bool {
        self.key()
            .is_some_and(|sym| crate::keyroute::modifier_key(sym).is_some())
    }
}

/// `[[global_shortcuts]]` as entries. A repeated (app, id) keeps the first and
/// unbindable keys leave the entry unassigned; both are logged, neither fails the file.
pub(super) fn global_shortcuts(list: Vec<FileGlobalShortcut>) -> Vec<GlobalShortcut> {
    let mut out: Vec<GlobalShortcut> = Vec::new();
    for e in list {
        if out.iter().any(|o| o.app == e.app && o.id == e.id) {
            log::warn!(
                "global_shortcuts: {} {} is listed twice; the first counts",
                e.app,
                e.id
            );
            continue;
        }
        let chord = if e.keys.is_empty() {
            None
        } else if repriseconf::keybind::modifier_only(&e.keys) {
            log::warn!(
                "global_shortcuts: {} {}: {:?} is modifier-only",
                e.app,
                e.id,
                e.keys
            );
            None
        } else if repriseconf::keybind::types_text(&e.keys) {
            log::warn!(
                "global_shortcuts: {} {}: {:?} types text, so the app gets no key",
                e.app,
                e.id,
                e.keys
            );
            None
        } else {
            parse_keybind(&e.keys)
                .inspect_err(|err| log::warn!("global_shortcuts: {} {}: {err}", e.app, e.id))
                .ok()
        };
        out.push(GlobalShortcut {
            app: e.app,
            id: e.id,
            description: e.description,
            keys: e.keys,
            chord,
        });
    }
    out
}

/// "Mod+Mod+key" as (`keys::MOD_*` bits, lowercase keysym); a mouse chord is an error.
pub fn parse_keybind(s: &str) -> Result<(u32, u32), String> {
    match parse_chord(s)? {
        (mods, Trigger::Key(sym)) => Ok((mods, sym)),
        (_, Trigger::Mouse(_)) => Err(format!("{s:?} ends in a mouse trigger, not a key")),
    }
}

/// "Mod+Mod+key" or "Mod+trigger" as (`keys::MOD_*` bits, what fires it). A mouse trigger needs
/// a modifier and is never the left or right button (`repriseconf::keybind::check`).
pub fn parse_chord(s: &str) -> Result<(u32, Trigger), String> {
    let mut mods = 0u32;
    let parts: Vec<&str> = s.split('+').map(str::trim).collect();
    let (key, modparts) = parts.split_last().ok_or("empty keybind")?;
    if key.is_empty() {
        return Err(format!("keybind {s:?} has no key"));
    }
    for m in modparts {
        mods |= match m.to_ascii_lowercase().as_str() {
            "super" | "logo" | "mod4" | "win" => MOD_LOGO,
            "ctrl" | "control" => MOD_CTRL,
            "alt" | "mod1" => MOD_ALT,
            "shift" => MOD_SHIFT,
            other => return Err(format!("unknown modifier {other:?} in {s:?}")),
        };
    }
    if let Some(m) = repriseconf::keybind::Mouse::named(key) {
        if !m.bindable() {
            return Err(format!("{s:?}: the left and right buttons never bind"));
        }
        if mods == 0 {
            return Err(format!("{s:?}: a mouse trigger needs a modifier"));
        }
        return Ok((mods, Trigger::Mouse(m)));
    }
    let sym = crate::keys::from_name(key).ok_or_else(|| format!("unknown key {key:?} in {s:?}"))?;
    Ok((mods, Trigger::Key(crate::keys::to_lower(sym))))
}

pub(super) fn bind(keys: &str, action: Action) -> Keybind {
    let (mods, trigger) = parse_chord(keys).expect("default keybind");
    Keybind {
        mods,
        trigger,
        action,
    }
}
