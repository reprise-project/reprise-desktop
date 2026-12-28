//! `[[keybinds]]` as the settings sheet, portal and compositor agree on: the defaults a file's list
//! layers over, chord comparison, and the `keys` check. A chord ends in a key or a mouse trigger
//! ([`Mouse`]); a mouse chord needs a modifier and never ends in the left or right button.

pub use reprisekit::controls::hotkey::Refused;
pub use reprisekit::keycap::{Mouse, key_known, key_name, key_text, keysym};
use reprisekit::tr;

pub const MODIFIERS: &[&str] =
    &["super", "logo", "mod4", "win", "ctrl", "control", "alt", "mod1", "shift"];

/// Why `keys` would not bind, in words for an error box.
pub fn check(keys: &str) -> Result<(), String> {
    let parts: Vec<&str> = keys.split('+').map(str::trim).collect();
    let (key, mods) = parts.split_last().ok_or_else(ends_in_a_key)?;
    if key.is_empty() {
        return Err(ends_in_a_key());
    }
    if mods.iter().any(|m| !MODIFIERS.contains(&m.to_ascii_lowercase().as_str())) {
        return Err(tr!("keys-bad-modifier"));
    }
    if let Some(m) = Mouse::named(key) {
        return if !m.bindable() {
            Err(refusal(Refused::LeftRight))
        } else if mods.is_empty() {
            Err(refusal(Refused::NoModifier))
        } else {
            Ok(())
        };
    }
    if !key_known(key) {
        return Err(tr!("keys-unknown-key"));
    }
    Ok(())
}

/// Why a mouse trigger does not bind, in words for an error box or a hot-key field's note.
pub fn refusal(r: Refused) -> String {
    match r {
        Refused::NoModifier => tr!("keys-mouse-no-modifier"),
        Refused::LeftRight => tr!("keys-mouse-left-right"),
    }
}

/// The mouse trigger `keys` ends in; None for a key.
pub fn mouse(keys: &str) -> Option<Mouse> {
    keys.rsplit('+').next().and_then(|k| Mouse::named(k.trim()))
}

fn ends_in_a_key() -> String {
    tr!("keys-no-key")
}

pub const DEFAULTS: &[(&str, &str)] = &[
    ("Super+Return", "terminal"),
    ("Super+q", "close"),
    ("Alt+F4", "close"),
    ("Alt+Tab", "cycle"),
    ("Super+Tab", "flip"),
    ("Super+Shift+e", "logoff"),
    ("Super+l", "lock"),
    ("Ctrl+Escape", "startmenu"),
    ("Super+r", "run"),
    ("Alt+space", "windowmenu"),
    ("Super+Shift+b", "toggleframe"),
    ("Super+space", "launcher"),
    ("Ctrl+Shift+Escape", "task-manager"),
    ("Ctrl+Alt+Delete", "security"),
    ("Super+c", "center"),
    ("Super+Left", "snap-left"),
    ("Super+Right", "snap-right"),
    ("Super+Up", "snap-up"),
    ("Super+Down", "snap-down"),
    ("Super+Shift+Left", "move-output-left"),
    ("Super+Shift+Right", "move-output-right"),
    ("Super+Shift+Up", "move-output-up"),
    ("Super+Shift+Down", "move-output-down"),
    ("Super+Ctrl+Left", "desktop-prev"),
    ("Super+Ctrl+Right", "desktop-next"),
    ("Super+Ctrl+WheelUp", "desktop-prev"),
    ("Super+Ctrl+WheelDown", "desktop-next"),
    ("Super+Ctrl+Shift+Left", "desktop-carry-prev"),
    ("Super+Ctrl+Shift+Right", "desktop-carry-next"),
    ("Print", "screenshot"),
    ("Alt+Sys_Req", "screenshot-window"),
    ("Super+Shift+w", "screenshot-window"),
    ("Shift+Print", "screenshot-region"),
    ("Super+Shift+s", "screenshot-region"),
    ("Ctrl+Alt+Sys_Req", "screenshot-content"),
    ("Ctrl+Shift+Alt+r", "record-screen"),
    ("Super+Shift+c", "color-picker"),
    ("Super+v", "clipboard-history"),
    ("Super+period", "emoji-picker"),
    ("Super+equal", "zoom-in"),
    ("Super+minus", "zoom-out"),
    ("Super+0", "zoom-reset"),
    ("Super+1", "taskbar-item-1"),
    ("Super+2", "taskbar-item-2"),
    ("Super+3", "taskbar-item-3"),
    ("Super+4", "taskbar-item-4"),
    ("Super+5", "taskbar-item-5"),
    ("Super+6", "taskbar-item-6"),
    ("Super+7", "taskbar-item-7"),
    ("Super+8", "taskbar-item-8"),
    ("Super+9", "taskbar-item-9"),
    ("Super+d", "showdesktop"),
    ("Super+Home", "minimize-others"),
    ("Super+m", "minimize-all"),
    ("Super+Shift+m", "restore-minimized"),
    ("Super+comma", "peek-desktop"),
    ("Super+e", "explorer"),
    ("Super+i", "settings"),
    ("Super+Ctrl+c", "color-filter"),
    ("Super+Alt+s", "screen-reader"),
    ("Super+w", "overview"),
    ("Super+z", "snap-layouts"),
    ("Super+p", "display-switcher"),
    ("Super+t", "focus-taskbar"),
    ("Super+b", "focus-tray"),
    ("Super+Shift+n", "notifications"),
    ("Shift+Alt_L", "next-layout"),
    ("Super+grave", "tab-next"),
    ("Super+Page_Down", "tab-next"),
    ("Super+Page_Up", "tab-prev"),
    ("Alt+grave", "cycle-app"),
];

pub const MODIFIER_KEYS: &[&str] = &[
    "Shift_L",
    "Shift_R",
    "Control_L",
    "Control_R",
    "Alt_L",
    "Alt_R",
    "Meta_L",
    "Meta_R",
    "Super_L",
    "Super_R",
];

const MACHINE_KEYS: &[&str] = &[
    "XF86PowerOff",
    "XF86Sleep",
    "XF86AudioRaiseVolume",
    "XF86AudioLowerVolume",
    "XF86AudioMute",
    "XF86AudioMicMute",
    "XF86MonBrightnessUp",
    "XF86MonBrightnessDown",
    "XF86KbdBrightnessUp",
    "XF86KbdBrightnessDown",
    "XF86AudioPlay",
    "XF86AudioPause",
    "XF86AudioNext",
    "XF86AudioPrev",
    "XF86AudioStop",
    "XF86WLAN",
    "XF86TouchpadToggle",
    "XF86TouchpadOn",
    "XF86TouchpadOff",
    "XF86RFKill",
    "XF86RotationLockToggle",
];

fn split(keys: &str) -> Option<(Vec<&'static str>, &str)> {
    let parts: Vec<&str> = keys.split('+').map(str::trim).collect();
    let (key, mods) = parts.split_last()?;
    let mut out = Vec::new();
    for m in mods {
        out.push(match m.to_ascii_lowercase().as_str() {
            "super" | "logo" | "mod4" | "win" => "super",
            "ctrl" | "control" => "ctrl",
            "alt" | "mod1" => "alt",
            "shift" => "shift",
            _ => return None,
        });
    }
    out.sort_unstable();
    out.dedup();
    Some((out, key))
}

pub fn reserved(keys: &str) -> bool {
    let Some((mods, key)) = split(keys) else {
        return false;
    };
    let is = |name: &str| key.eq_ignore_ascii_case(name);
    let vt_f_key = || {
        let k = key.to_ascii_lowercase();
        k.strip_prefix('f')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=12).contains(&n))
    };
    (mods == ["shift", "super"] && is("Escape"))
        || key.to_ascii_lowercase().starts_with("xf86switch_vt_")
        || (mods == ["alt", "ctrl"] && vt_f_key())
        || (mods.is_empty() && MACHINE_KEYS.iter().any(|k| is(k)))
}

/// The modifier a modifier key holds, as `split` names it, and the key it counts as (Meta is Alt).
fn modifier_role(key: &str) -> Option<(&'static str, &'static str)> {
    let k = key.to_ascii_lowercase();
    Some(match k.as_str() {
        "shift_l" => ("shift", "Shift_L"),
        "shift_r" => ("shift", "Shift_R"),
        "control_l" => ("ctrl", "Control_L"),
        "control_r" => ("ctrl", "Control_R"),
        "alt_l" | "meta_l" => ("alt", "Alt_L"),
        "alt_r" | "meta_r" => ("alt", "Alt_R"),
        "super_l" => ("super", "Super_L"),
        "super_r" => ("super", "Super_R"),
        _ => return None,
    })
}

/// Whether two `keys` name one chord: the same modifiers and keysym, whatever the spelling and
/// order. A modifier-only chord counts its key among its modifiers and its key's side must agree,
/// so "Alt+Shift_L" and "Shift+Alt_L" are one chord and "Alt+Shift_R" is another.
pub fn same(a: &str, b: &str) -> bool {
    let (Some((ma, ka)), Some((mb, kb))) = (split(a), split(b)) else {
        return false;
    };
    if let (Some((ra, sa)), Some((rb, sb))) = (modifier_role(ka), modifier_role(kb)) {
        let held = |mut m: Vec<&'static str>, r| {
            m.push(r);
            m.sort_unstable();
            m.dedup();
            m
        };
        let side = |key: &str| key.ends_with("_R");
        return held(ma, ra) == held(mb, rb) && side(sa) == side(sb);
    }
    if let Some(m) = Mouse::named(ka) {
        return ma == mb && Mouse::named(kb) == Some(m);
    }
    ma == mb && keysym(ka).is_some_and(|s| keysym(kb) == Some(s))
}

/// The action that unbinds a chord, the defaults' included.
pub const NONE: &str = "none";

/// The binds a `[[keybinds]]` list runs with, layered over [`DEFAULTS`]: the entries on a
/// default's chord take its place (a [`NONE`] entry binds nothing), every other default stays,
/// and the remaining entries follow in file order. `bind` reads an entry's keys and action.
pub fn layered<T>(
    entries: Vec<T>,
    bind: impl Fn(&T) -> (&str, &str),
    default: impl Fn(&'static str, &'static str) -> T,
) -> Vec<T> {
    let mut rest: Vec<Option<T>> = entries.into_iter().map(Some).collect();
    let mut out = Vec::new();
    let binds = |e: &T| bind(e).1 != NONE;
    for &(keys, action) in DEFAULTS {
        let mut replaced = false;
        for slot in &mut rest {
            if slot.as_ref().is_some_and(|e| same(bind(e).0, keys)) {
                replaced = true;
                out.extend(slot.take().filter(|e| binds(e)));
            }
        }
        if !replaced {
            out.push(default(keys, action));
        }
    }
    out.extend(rest.into_iter().flatten().filter(|e| binds(e)));
    out
}

const CARET_KEYS: &[&str] = &[
    "Left",
    "Right",
    "Up",
    "Down",
    "Home",
    "End",
    "Page_Up",
    "Page_Down",
    "KP_Left",
    "KP_Right",
    "KP_Up",
    "KP_Down",
    "KP_Home",
    "KP_End",
    "KP_Page_Up",
    "KP_Page_Down",
];

/// Whether `keys` types or edits text in a focused field: no Ctrl, Alt or Super, and a key that
/// types a character (Return, Tab, BackSpace, Delete, Escape too) or moves the caret.
pub fn types_text(keys: &str) -> bool {
    let Some((mods, key)) = split(keys) else {
        return false;
    };
    if mods.iter().any(|m| *m != "shift") {
        return false;
    }
    let Some(sym) = keysym(key) else {
        return false;
    };
    reprisekit::keycap::types_char(sym) || CARET_KEYS.iter().any(|k| keysym(k) == Some(sym))
}

pub fn modifier_only(keys: &str) -> bool {
    split(keys).is_some_and(|(_, key)| MODIFIER_KEYS.iter().any(|m| key.eq_ignore_ascii_case(m)))
}

pub const WINDOWS: &str = "windows";
pub const DESKTOPS: &str = "desktops";
pub const LAUNCH: &str = "launch";
pub const SCREENSHOTS: &str = "screenshots";
pub const MEDIA: &str = "media";
pub const ACCESSIBILITY: &str = "accessibility";
pub const SYSTEM: &str = "system";
pub const PROGRAMS: &str = "programs";

/// What the key sheet writes over the actions of `group`, one of the constants above.
pub fn heading(group: &str) -> String {
    tr!("keybind-heading", group = group)
}

/// `taskbar-item-N`: task button N of the row, pinned slots first.
pub const TASKBAR_ITEMS: [&str; 10] = [
    "taskbar-item-1",
    "taskbar-item-2",
    "taskbar-item-3",
    "taskbar-item-4",
    "taskbar-item-5",
    "taskbar-item-6",
    "taskbar-item-7",
    "taskbar-item-8",
    "taskbar-item-9",
    "taskbar-item-10",
];

pub const DESKTOP_ITEMS: [&str; 9] = [
    "desktop-1",
    "desktop-2",
    "desktop-3",
    "desktop-4",
    "desktop-5",
    "desktop-6",
    "desktop-7",
    "desktop-8",
    "desktop-9",
];

pub const DESKTOP_CARRY_ITEMS: [&str; 9] = [
    "desktop-carry-1",
    "desktop-carry-2",
    "desktop-carry-3",
    "desktop-carry-4",
    "desktop-carry-5",
    "desktop-carry-6",
    "desktop-carry-7",
    "desktop-carry-8",
    "desktop-carry-9",
];

type Name = fn() -> String;

/// Every `[[keybinds]]` action but `spawn`: its id, the key sheet heading it is listed under and
/// what it does in words.
pub const ACTION_NAMES: &[(&str, &str, Name)] = &[
    ("close", WINDOWS, || tr!("keybind-close")),
    ("cycle", WINDOWS, || tr!("keybind-cycle")),
    ("cycle-app", WINDOWS, || tr!("keybind-cycle-app")),
    ("flip", WINDOWS, || tr!("keybind-flip")),
    ("maximize", WINDOWS, || tr!("keybind-maximize")),
    ("minimize", WINDOWS, || tr!("keybind-minimize")),
    ("windowmenu", WINDOWS, || tr!("keybind-windowmenu")),
    ("showdesktop", WINDOWS, || tr!("keybind-showdesktop")),
    ("minimize-others", WINDOWS, || tr!("keybind-minimize-others")),
    ("minimize-all", WINDOWS, || tr!("keybind-minimize-all")),
    ("restore-minimized", WINDOWS, || tr!("keybind-restore-minimized")),
    ("peek-desktop", WINDOWS, || tr!("keybind-peek-desktop")),
    ("toggleframe", WINDOWS, || tr!("keybind-toggleframe")),
    ("alwaysontop", WINDOWS, || tr!("keybind-alwaysontop")),
    ("mini-view", WINDOWS, || tr!("keybind-mini-view")),
    ("center", WINDOWS, || tr!("keybind-center")),
    ("tab-next", WINDOWS, || tr!("keybind-tab-next")),
    ("tab-prev", WINDOWS, || tr!("keybind-tab-prev")),
    ("snap-left", WINDOWS, || tr!("keybind-snap-left")),
    ("snap-right", WINDOWS, || tr!("keybind-snap-right")),
    ("snap-up", WINDOWS, || tr!("keybind-snap-up")),
    ("snap-down", WINDOWS, || tr!("keybind-snap-down")),
    ("snap-layouts", WINDOWS, || tr!("keybind-snap-layouts")),
    ("overview", WINDOWS, || tr!("keybind-overview")),
    ("move-output-left", WINDOWS, || tr!("keybind-move-output-left")),
    ("move-output-right", WINDOWS, || tr!("keybind-move-output-right")),
    ("move-output-up", WINDOWS, || tr!("keybind-move-output-up")),
    ("move-output-down", WINDOWS, || tr!("keybind-move-output-down")),
    ("desktop-prev", DESKTOPS, || tr!("keybind-desktop-prev")),
    ("desktop-next", DESKTOPS, || tr!("keybind-desktop-next")),
    ("desktop-carry-prev", DESKTOPS, || tr!("keybind-desktop-carry-prev")),
    ("desktop-carry-next", DESKTOPS, || tr!("keybind-desktop-carry-next")),
    ("all-desktops", DESKTOPS, || tr!("keybind-all-desktops")),
    ("desktop-1", DESKTOPS, || tr!("keybind-desktop-1")),
    ("desktop-2", DESKTOPS, || tr!("keybind-desktop-2")),
    ("desktop-3", DESKTOPS, || tr!("keybind-desktop-3")),
    ("desktop-4", DESKTOPS, || tr!("keybind-desktop-4")),
    ("desktop-5", DESKTOPS, || tr!("keybind-desktop-5")),
    ("desktop-6", DESKTOPS, || tr!("keybind-desktop-6")),
    ("desktop-7", DESKTOPS, || tr!("keybind-desktop-7")),
    ("desktop-8", DESKTOPS, || tr!("keybind-desktop-8")),
    ("desktop-9", DESKTOPS, || tr!("keybind-desktop-9")),
    ("desktop-carry-1", DESKTOPS, || tr!("keybind-desktop-carry-1")),
    ("desktop-carry-2", DESKTOPS, || tr!("keybind-desktop-carry-2")),
    ("desktop-carry-3", DESKTOPS, || tr!("keybind-desktop-carry-3")),
    ("desktop-carry-4", DESKTOPS, || tr!("keybind-desktop-carry-4")),
    ("desktop-carry-5", DESKTOPS, || tr!("keybind-desktop-carry-5")),
    ("desktop-carry-6", DESKTOPS, || tr!("keybind-desktop-carry-6")),
    ("desktop-carry-7", DESKTOPS, || tr!("keybind-desktop-carry-7")),
    ("desktop-carry-8", DESKTOPS, || tr!("keybind-desktop-carry-8")),
    ("desktop-carry-9", DESKTOPS, || tr!("keybind-desktop-carry-9")),
    ("launcher", LAUNCH, || tr!("keybind-launcher")),
    ("startmenu", LAUNCH, || tr!("keybind-startmenu")),
    ("run", LAUNCH, || tr!("keybind-run")),
    ("task-manager", LAUNCH, || tr!("keybind-task-manager")),
    ("terminal", LAUNCH, || tr!("keybind-terminal")),
    ("browser", LAUNCH, || tr!("keybind-browser")),
    ("explorer", LAUNCH, || tr!("keybind-explorer")),
    ("settings", LAUNCH, || tr!("keybind-settings")),
    ("taskbar-item-1", LAUNCH, || tr!("keybind-taskbar-item-1")),
    ("taskbar-item-2", LAUNCH, || tr!("keybind-taskbar-item-2")),
    ("taskbar-item-3", LAUNCH, || tr!("keybind-taskbar-item-3")),
    ("taskbar-item-4", LAUNCH, || tr!("keybind-taskbar-item-4")),
    ("taskbar-item-5", LAUNCH, || tr!("keybind-taskbar-item-5")),
    ("taskbar-item-6", LAUNCH, || tr!("keybind-taskbar-item-6")),
    ("taskbar-item-7", LAUNCH, || tr!("keybind-taskbar-item-7")),
    ("taskbar-item-8", LAUNCH, || tr!("keybind-taskbar-item-8")),
    ("taskbar-item-9", LAUNCH, || tr!("keybind-taskbar-item-9")),
    ("taskbar-item-10", LAUNCH, || tr!("keybind-taskbar-item-10")),
    ("clipboard-history", LAUNCH, || tr!("keybind-clipboard-history")),
    ("emoji-picker", LAUNCH, || tr!("keybind-emoji-picker")),
    ("color-picker", LAUNCH, || tr!("keybind-color-picker")),
    ("screenshot", SCREENSHOTS, || tr!("keybind-screenshot")),
    ("screenshot-window", SCREENSHOTS, || tr!("keybind-screenshot-window")),
    ("screenshot-region", SCREENSHOTS, || tr!("keybind-screenshot-region")),
    ("screenshot-content", SCREENSHOTS, || tr!("keybind-screenshot-content")),
    ("record-screen", SCREENSHOTS, || tr!("keybind-record-screen")),
    ("record-region", SCREENSHOTS, || tr!("keybind-record-region")),
    ("volume-up", MEDIA, || tr!("keybind-volume-up")),
    ("volume-down", MEDIA, || tr!("keybind-volume-down")),
    ("mute", MEDIA, || tr!("keybind-mute")),
    ("mic-mute", MEDIA, || tr!("keybind-mic-mute")),
    ("brightness-up", MEDIA, || tr!("keybind-brightness-up")),
    ("brightness-down", MEDIA, || tr!("keybind-brightness-down")),
    ("kbd-brightness-up", MEDIA, || tr!("keybind-kbd-brightness-up")),
    ("kbd-brightness-down", MEDIA, || tr!("keybind-kbd-brightness-down")),
    ("play-pause", MEDIA, || tr!("keybind-play-pause")),
    ("next", MEDIA, || tr!("keybind-next")),
    ("prev", MEDIA, || tr!("keybind-prev")),
    ("stop", MEDIA, || tr!("keybind-stop")),
    ("wifi", MEDIA, || tr!("keybind-wifi")),
    ("touchpad", MEDIA, || tr!("keybind-touchpad")),
    ("touchpad-on", MEDIA, || tr!("keybind-touchpad-on")),
    ("touchpad-off", MEDIA, || tr!("keybind-touchpad-off")),
    ("airplane-mode", MEDIA, || tr!("keybind-airplane-mode")),
    ("rotation-lock", MEDIA, || tr!("keybind-rotation-lock")),
    ("zoom-in", ACCESSIBILITY, || tr!("keybind-zoom-in")),
    ("zoom-out", ACCESSIBILITY, || tr!("keybind-zoom-out")),
    ("zoom-reset", ACCESSIBILITY, || tr!("keybind-zoom-reset")),
    ("color-filter", ACCESSIBILITY, || tr!("keybind-color-filter")),
    ("screen-reader", ACCESSIBILITY, || tr!("keybind-screen-reader")),
    ("lock", SYSTEM, || tr!("keybind-lock")),
    ("security", SYSTEM, || tr!("keybind-security")),
    ("logoff", SYSTEM, || tr!("keybind-logoff")),
    ("turnoff", SYSTEM, || tr!("keybind-turnoff")),
    ("exit", SYSTEM, || tr!("keybind-exit")),
    ("do-not-disturb", SYSTEM, || tr!("keybind-do-not-disturb")),
    ("notifications", SYSTEM, || tr!("keybind-notifications")),
    ("night-light", SYSTEM, || tr!("keybind-night-light")),
    ("display-switcher", SYSTEM, || tr!("keybind-display-switcher")),
    ("focus-taskbar", SYSTEM, || tr!("keybind-focus-taskbar")),
    ("focus-tray", SYSTEM, || tr!("keybind-focus-tray")),
    ("next-layout", SYSTEM, || tr!("keybind-next-layout")),
];

/// `action` under its current id: an id an action had before it was renamed gives the new one.
pub fn current_name(action: &str) -> &str {
    match action {
        "move-output-prev" => "move-output-left",
        "move-output-next" => "move-output-right",
        a => a,
    }
}

/// The group ([`heading`]) and plain name of action `action`; None for `spawn` and an unknown id.
pub fn describe(action: &str) -> Option<(&'static str, String)> {
    let (_, group, name) = ACTION_NAMES.iter().find(|(id, ..)| *id == action)?;
    Some((group, name()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_rejects_what_the_compositor_rejects() {
        assert_eq!(check("Super+Shift+b"), Ok(()));
        assert_eq!(check("Super + t"), Ok(()));
        assert_eq!(check("Ctrl+Alt+F3"), Ok(()));
        assert!(check("Super+foo").is_err());
        assert!(check("Super+").is_err());
        assert!(check("Bogus+x").is_err());
        assert!(check("").is_err());
    }

    #[test]
    fn a_mouse_chord_needs_a_modifier_and_no_left_or_right_click() {
        for keys in [
            "Super+Ctrl+WheelDown",
            "Super+WheelUp",
            "Alt+WheelLeft",
            "Shift+WheelRight",
            "Super+Middle",
            "Super+Back",
            "Ctrl+Forward",
            "Super+Button8",
            "Super+Button14",
        ] {
            assert_eq!(check(keys), Ok(()), "{keys}");
            assert!(mouse(keys).is_some(), "{keys}");
        }
        assert_eq!(
            check("WheelDown"),
            Err("Hold a modifier with the wheel or a mouse button.".into())
        );
        assert!(check("Back").is_err());
        let left_right = Err("The left and right buttons never start a shortcut.".into());
        assert_eq!(check("Super+Button1"), left_right);
        assert_eq!(check("Ctrl+Button3"), left_right);
        assert!(check("Super+Button4").is_err(), "the X11 wheel buttons are WheelUp and on");
        assert_eq!(check("Super+Left"), Ok(()), "Left is the arrow key");
        assert_eq!(mouse("Super+Left"), None);
    }

    #[test]
    fn mouse_chords_compare_by_trigger_and_modifiers() {
        assert!(same("Super+Back", "win+button8"));
        assert!(same("Ctrl+Super+wheeldown", "Super+Ctrl+WheelDown"));
        assert!(!same("Super+Back", "Super+Forward"));
        assert!(!same("Super+WheelUp", "Ctrl+Super+WheelUp"));
        assert!(!same("Super+Back", "Super+b"));
        assert!(!types_text("Shift+WheelDown"));
        assert!(!modifier_only("Super+Middle"));
    }

    #[test]
    fn bare_typing_and_caret_keys_type_text() {
        for keys in [
            "a",
            "Shift+a",
            "1",
            "space",
            "Return",
            "KP_Enter",
            "Tab",
            "BackSpace",
            "Delete",
            "Escape",
            "Left",
            "Page_Down",
            "KP_Home",
            "slash",
            "eacute",
        ] {
            assert!(types_text(keys), "{keys} types text");
        }
        for keys in [
            "Pause",
            "F13",
            "F24",
            "XF86AudioPlay",
            "Ctrl+a",
            "Alt+Return",
            "Super+space",
            "Ctrl+Shift+Left",
        ] {
            assert!(!types_text(keys), "{keys} types no text");
        }
    }

    #[test]
    fn the_desktop_keeps_its_escape_power_media_and_vt_keys() {
        assert!(reserved("Super+Shift+Escape"));
        assert!(reserved("shift+super+escape"));
        assert!(reserved("XF86PowerOff"));
        assert!(reserved("XF86AudioPlay"));
        assert!(reserved("Ctrl+Alt+XF86Switch_VT_1"));
        assert!(!reserved("Pause"));
        assert!(!reserved("Ctrl+XF86AudioPlay"), "a media key with a modifier is free");
        assert!(!reserved("Super+Escape"));
        assert!(reserved("Ctrl+Alt+F1"), "Ctrl+Alt+F1 switches the VT");
        assert!(reserved("alt+control+f12"));
        assert!(!reserved("Ctrl+Alt+F13"));
        assert!(!reserved("Ctrl+F1"));
        assert!(!reserved("Ctrl+Alt+Shift+F1"));
    }

    #[test]
    fn chords_compare_by_modifiers_and_keysym() {
        assert_eq!(keysym("Page_Up"), Some(0xff55));
        assert_eq!(keysym("prior"), Some(0xff55));
        assert_eq!(keysym("B"), Some(0x62), "lower-cased");
        assert_eq!(keysym("Nope"), None);
        assert_eq!(keysym(""), None);
        assert!(same("Prior", "Page_Up"), "two names of one keysym");
        assert!(same("Ctrl+Prior", "control+page_up"));
        assert!(same("Super+B", "win+b"));
        assert!(same("Shift+Alt+x", "Alt+Shift+x"));
        assert!(!same("Prior", "Next"));
        assert!(!same("Ctrl+Prior", "Prior"));
        assert!(!same("Bogus+x", "Bogus+x"), "an unknown modifier binds nothing");
        assert!(!same("Nope", "Nope"), "an unknown key binds nothing");
    }

    #[test]
    fn a_modifier_only_chord_is_one_chord_in_either_order() {
        assert!(same("Alt+Shift_L", "Shift+Alt_L"));
        assert!(same("shift+alt_l", "Alt+Shift_L"));
        assert!(same("Shift+Meta_L", "Shift+Alt_L"), "Meta is Alt");
        assert!(same("Ctrl+Alt+Shift_L", "Shift+Ctrl+Alt_L"));
        assert!(!same("Shift+Alt_L", "Shift+Alt_R"), "the key's side counts");
        assert!(
            !same("Alt+Shift_R", "Shift+Alt_L"),
            "the key's side counts with the roles swapped"
        );
        assert!(!same("Shift+Alt_L", "Ctrl+Shift_L"));
        assert!(!same("Shift+Alt_L", "Alt_L"));
        assert!(!same("Ctrl+Alt+Shift_L", "Alt+Shift_L"));
        assert!(!same("Shift+Alt_L", "Shift+a"));
    }

    #[test]
    fn a_swapped_modifier_only_entry_replaces_the_default() {
        let out = run(&[("Alt+Shift_L", "next-layout")]);
        assert_eq!(out.len(), DEFAULTS.len());
        assert!(out.contains(&("Alt+Shift_L", "next-layout")));
        assert!(!out.contains(&("Shift+Alt_L", "next-layout")));
        let out = run(&[("Alt+Shift_L", NONE)]);
        assert!(!out.iter().any(|&(k, _)| k == "Shift+Alt_L"));
        let out = run(&[("Alt+Shift_R", "next-layout")]);
        assert!(out.contains(&("Shift+Alt_L", "next-layout")), "the right Shift is another chord");
    }

    #[test]
    fn a_chord_ending_in_a_modifier_is_modifier_only() {
        assert!(modifier_only("Shift+Alt_L"));
        assert!(modifier_only("Super_L"));
        assert!(!modifier_only("Shift+a"));
        assert!(!modifier_only("Pause"));
    }

    fn run(file: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
        layered(file.to_vec(), |&(k, a)| (k, a), |k, a| (k, a))
    }

    #[test]
    fn an_entry_on_a_new_chord_is_added_after_every_default() {
        let out = run(&[("Super+F9", "lock")]);
        assert_eq!(out[..DEFAULTS.len()], *DEFAULTS);
        assert_eq!(out[DEFAULTS.len()..], [("Super+F9", "lock")]);
    }

    #[test]
    fn an_entry_on_a_default_chord_takes_its_place() {
        let out = run(&[("super+Q", "minimize")]);
        assert_eq!(out.len(), DEFAULTS.len());
        assert_eq!(out[1], ("super+Q", "minimize"));
        assert!(!out.contains(&("Super+q", "close")));
    }

    #[test]
    fn none_unbinds_a_default_chord() {
        for chord in ["Win+Tab", "Ctrl+Super+WheelDown"] {
            let out = run(&[(chord, NONE)]);
            assert_eq!(out.len(), DEFAULTS.len() - 1);
            assert!(!out.iter().any(|&(k, a)| same(k, chord) || a == NONE), "{chord}");
        }
    }

    #[test]
    fn a_rebound_action_keeps_its_default_chord() {
        let out = run(&[("Super+x", "close")]);
        assert!(out.contains(&("Super+q", "close")));
        assert!(out.contains(&("Super+x", "close")));
        let out = run(&[("Super+x", "close"), ("Super+q", NONE)]);
        assert!(!out.contains(&("Super+q", "close")), "none frees the old chord");
        assert!(out.contains(&("Super+x", "close")));
    }

    #[test]
    fn an_old_full_list_gains_a_default_it_lacks() {
        let old: Vec<_> = (DEFAULTS.iter().copied()).filter(|&(k, _)| k != "Super+Tab").collect();
        assert_eq!(run(&old), DEFAULTS);
    }

    #[test]
    fn every_action_has_a_heading_and_a_plain_name() {
        assert_eq!(describe("toggleframe"), Some((WINDOWS, "Hide or show the frame".into())));
        assert_eq!(describe("exit"), Some((SYSTEM, "Log off without asking".into())));
        assert_eq!(
            describe("desktop-carry-prev"),
            Some((DESKTOPS, "Take the window to the previous one".into()))
        );
        assert_eq!(
            describe("screenshot-region").map(|(_, name)| name),
            Some("Screenshot of an area".into())
        );
        assert_eq!(describe("spawn"), None);
        let headings =
            [WINDOWS, DESKTOPS, LAUNCH, SCREENSHOTS, MEDIA, ACCESSIBILITY, SYSTEM, PROGRAMS];
        let mut ids = std::collections::HashSet::new();
        for (id, heading, _) in ACTION_NAMES {
            assert!(headings.contains(heading), "{id}: {heading}");
            assert!(ids.insert(id), "{id} is listed twice");
        }
    }

    #[test]
    fn the_example_config_lists_every_action_and_default_bind() {
        let text = include_str!("../../../config.example.toml");
        assert!(text.contains("#action = \"spawn\"\n#command = "));
        let list = text
            .split_once("# Every other action is one of these names:\n")
            .expect("the [[keybinds]] preamble lists the action names")
            .1;
        let mut listed: Vec<(String, Vec<String>)> = Vec::new();
        for line in list.lines() {
            if let Some(more) = line.strip_prefix("#     ") {
                let (_, ids) = listed.last_mut().expect("a heading line comes first");
                ids.extend(more.split_whitespace().map(String::from));
            } else if let Some((heading, ids)) =
                line.strip_prefix("#   ").and_then(|l| l.split_once(": "))
            {
                let ids = ids.split_whitespace().map(String::from).collect();
                listed.push((heading.to_string(), ids));
            } else {
                break;
            }
        }
        let mut expected: Vec<(String, Vec<String>)> = Vec::new();
        for (id, group, _) in ACTION_NAMES {
            match expected.last_mut() {
                Some((h, ids)) if *h == heading(group) => ids.push(id.to_string()),
                _ => expected.push((heading(group), vec![id.to_string()])),
            }
        }
        assert_eq!(listed, expected);
        let binds = text.split_once("# The defaults:\n").expect("the table of default binds").1;
        let binds: Vec<(&str, &str)> = (binds.lines())
            .map_while(|l| l.strip_prefix("#   ")?.split_once(' '))
            .map(|(keys, action)| (keys, action.trim_start()))
            .collect();
        assert_eq!(binds, DEFAULTS);
    }

    #[test]
    fn every_default_bind_checks() {
        for (keys, _) in DEFAULTS {
            check(keys).unwrap_or_else(|e| panic!("{keys}: {e}"));
        }
    }
}
