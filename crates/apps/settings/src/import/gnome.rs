//! GNOME's settings from `dconf dump /`: the keys a user changed, each a GVariant in text form.

use super::{Device, Launcher, Setting, other};
use gio::glib::Variant;
use reprisefs::apps::DesktopId;
use reprisekit::tr;
use std::collections::{BTreeMap, HashMap};

/// The number a key holds, whatever its type.
fn num(v: &Variant) -> Option<f64> {
    (v.get::<f64>())
        .or_else(|| v.get::<i32>().map(f64::from))
        .or_else(|| v.get::<u32>().map(f64::from))
        .or_else(|| v.get::<i64>().map(|n| n as f64))
        .or_else(|| v.get::<u64>().map(|n| n as f64))
}

/// The texts of a list of them; none in any other value.
fn strs(v: &Variant) -> Vec<&str> {
    v.array_iter_str().map(Iterator::collect).unwrap_or_default()
}

/// By directory (no leading slash) and name.
pub(super) fn parse_dump(text: &str) -> HashMap<(String, String), Variant> {
    let mut out = HashMap::new();
    let mut dir = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(d) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            dir = d.trim_matches('/').to_string();
        } else if let Some((k, v)) = line.split_once('=')
            && let Ok(v) = Variant::parse(None, v.trim())
        {
            out.insert((dir.clone(), k.trim().to_string()), v);
        }
    }
    out
}

const INTERFACE: &str = "org/gnome/desktop/interface";
const MOUSE: &str = "org/gnome/desktop/peripherals/mouse";
const TOUCHPAD: &str = "org/gnome/desktop/peripherals/touchpad";
const KEYBOARD: &str = "org/gnome/desktop/peripherals/keyboard";
const SOURCES: &str = "org/gnome/desktop/input-sources";
const BACKGROUND: &str = "org/gnome/desktop/background";
const COLOR: &str = "org/gnome/settings-daemon/plugins/color";
const WM: &str = "org/gnome/desktop/wm/preferences";

const MEDIA_KEYS: &str = "org/gnome/settings-daemon/plugins/media-keys";
/// The dconf folders whose keys each name an action and hold its chords.
const KEYBINDINGS: [&str; 5] = [
    "org/gnome/desktop/wm/keybindings",
    "org/gnome/shell/keybindings",
    "org/gnome/mutter/keybindings",
    "org/gnome/mutter/wayland/keybindings",
    MEDIA_KEYS,
];

/// GNOME's actions that Reprise has too, under its name for each.
pub(super) const ACTIONS: &[(&str, &str)] = &[
    ("activate-window-menu", "windowmenu"),
    ("always-on-top", "alwaysontop"),
    ("close", "close"),
    ("cycle-group", "cycle-app"),
    ("maximize", "maximize"),
    ("minimize", "minimize"),
    ("move-to-center", "center"),
    ("move-to-monitor-down", "move-output-down"),
    ("move-to-monitor-left", "move-output-left"),
    ("move-to-monitor-right", "move-output-right"),
    ("move-to-monitor-up", "move-output-up"),
    ("move-to-workspace-left", "desktop-carry-prev"),
    ("move-to-workspace-right", "desktop-carry-next"),
    ("panel-main-menu", "startmenu"),
    ("panel-run-dialog", "run"),
    ("show-desktop", "showdesktop"),
    ("switch-applications", "cycle"),
    ("switch-group", "cycle-app"),
    ("switch-input-source", "next-layout"),
    ("switch-to-workspace-left", "desktop-prev"),
    ("switch-to-workspace-right", "desktop-next"),
    ("switch-windows", "cycle"),
    ("toggle-maximized", "maximize"),
    ("screenshot-window", "screenshot-window"),
    ("show-screen-recording-ui", "record-screen"),
    ("show-screenshot-ui", "screenshot"),
    ("toggle-message-tray", "notifications"),
    ("toggle-overview", "overview"),
    ("toggle-tiled-left", "snap-left"),
    ("toggle-tiled-right", "snap-right"),
    ("control-center", "settings"),
    ("home", "explorer"),
    ("logout", "logoff"),
    ("magnifier-zoom-in", "zoom-in"),
    ("magnifier-zoom-out", "zoom-out"),
    ("mic-mute", "mic-mute"),
    ("screenreader", "screen-reader"),
    ("screensaver", "lock"),
    ("terminal", "terminal"),
    ("volume-down", "volume-down"),
    ("volume-mute", "mute"),
    ("volume-up", "volume-up"),
];

fn action(key: &str) -> Option<&'static str> {
    ACTIONS.iter().find(|(k, _)| *k == key).map(|(_, a)| *a)
}

/// Reprise's words for it, else the words of the key.
fn action_name(key: &str) -> String {
    use repriseconf::keybind::{DESKTOPS, describe};
    // Reprise names what it does with desktops for a list under that heading.
    match action(key).and_then(describe) {
        Some((heading, name)) if heading != DESKTOPS => return name,
        _ => {}
    }
    let words = key.replace('-', " ");
    let mut rest = words.chars();
    let first = rest.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + rest.as_str()
}

/// Whether Reprise runs `action` for the chord `accel`, as GNOME writes it, unless told otherwise.
fn is_default(action: &str, accel: &str) -> bool {
    let (mods, key) = split(accel);
    let keys = format!("{mods}{key}");
    (repriseconf::keybind::DEFAULTS.iter())
        .any(|(k, a)| *a == action && repriseconf::keybind::same(k, &keys))
}

/// GNOME's `<Control><Alt>c` as `Ctrl+Alt+` and `c`.
fn split(accel: &str) -> (String, &str) {
    let mut rest = accel;
    let mut out = String::new();
    while let Some((name, after)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
        out.push_str(match name.to_ascii_lowercase().as_str() {
            "primary" | "control" | "ctrl" | "ctl" => "Ctrl",
            "shift" | "shft" => "Shift",
            "alt" | "mod1" => "Alt",
            "super" | "mod4" => "Super",
            _ => name,
        });
        out.push('+');
        rest = after;
    }
    (out, rest)
}

/// GNOME's `<Control><Alt>c` as `Ctrl+Alt+C`.
fn chord(accel: &str) -> String {
    let (mut out, rest) = split(accel);
    let key = reprisekit::keycap::keysym(rest).map(reprisekit::keycap::key_text);
    out.push_str(key.as_deref().unwrap_or(rest));
    reprisekit::keycap::shown_chord(&out)
}

/// The longest name of a custom shortcut a row shows, in characters.
const NAME_MAX: usize = 60;

/// `action: chords` each, sorted, without those Reprise has already. Two of GNOME's keys for one
/// action are one row.
fn shortcuts(keys: &HashMap<(String, String), Variant>) -> Vec<String> {
    fn accels(v: &Variant) -> Option<Vec<&str>> {
        let all = match v.str() {
            Some(s) => vec![s],
            None => v.array_iter_str().ok()?.collect(),
        };
        Some(all.into_iter().filter(|a| !a.is_empty()).collect())
    }
    let chords = |set: &[&str]| match set {
        [] => tr!("import-none"),
        set => set.iter().map(|a| chord(a)).collect::<Vec<_>>().join(", "),
    };
    const CUSTOM: &str = "custom-keybindings";
    let get = |dir: &str, key: &str| keys.get(&(dir.to_string(), key.to_string()));
    // By action: each of GNOME's keys for it with its chords.
    let mut changed: BTreeMap<&str, BTreeMap<&str, Vec<&str>>> = BTreeMap::new();
    for ((dir, key), v) in keys {
        if KEYBINDINGS.contains(&dir.as_str())
            && key != CUSTOM
            && let Some(set) = accels(v)
        {
            let of = action(key).unwrap_or(key);
            changed.entry(of).or_default().insert(key, set);
        }
    }
    let changed = changed.into_iter().filter_map(|(action, keys)| {
        let here = |set: &Vec<&str>| !set.is_empty() && set.iter().all(|a| is_default(action, a));
        let name = action_name(keys.keys().next()?);
        let (same, other): (Vec<_>, Vec<_>) = keys.into_values().partition(here);
        if !same.is_empty() && other.iter().all(Vec::is_empty) {
            return None;
        }
        let mut set: Vec<&str> = Vec::new();
        for accel in other.into_iter().flatten() {
            if !set.contains(&accel) {
                set.push(accel);
            }
        }
        Some(format!("{name}: {}", chords(&set)))
    });
    // GNOME leaves a removed shortcut's folder behind, off this list.
    let custom = get(MEDIA_KEYS, CUSTOM).map(strs).unwrap_or_default();
    let added = custom.into_iter().filter_map(|path| {
        let dir = path.trim_matches('/');
        let text = |key| {
            let text = reprisefs::names::shown_line(get(dir, key)?.str()?, NAME_MAX);
            Some(text).filter(|t| !t.trim().is_empty())
        };
        let keys = chords(&accels(get(dir, "binding")?)?);
        Some(match text("name").or_else(|| text("command")) {
            Some(name) => format!("{name}: {keys}"),
            None => keys,
        })
    });
    let mut out: Vec<String> = changed.chain(added).collect();
    out.sort();
    out
}

/// A dconf `file://` URI's path, or the text when it is a plain path.
fn uri_path(uri: &str) -> Option<String> {
    let path = match uri.strip_prefix("file://") {
        Some(p) => String::from_utf8(reprisefs::trash::percent_decode(p)).ok()?,
        None if uri.starts_with('/') => uri.to_string(),
        None => return None,
    };
    Some(path)
}

/// "20.5" hours as "20:30".
fn hours(h: f64) -> String {
    let m = (h.rem_euclid(24.0) * 60.0).round() as i64 % (24 * 60);
    format!("{:02}:{:02}", m / 60, m % 60)
}

pub(super) fn settings(dump: &str) -> Vec<Setting> {
    let keys = parse_dump(dump);
    let get = |dir: &str, key: &str| keys.get(&(dir.to_string(), key.to_string()));
    let mut out = Vec::new();

    let dark = get(INTERFACE, "color-scheme").and_then(Variant::str).map(|s| s == "prefer-dark");
    let picture = |key: &str| get(BACKGROUND, key).and_then(Variant::str).and_then(uri_path);
    let dark_picture = picture("picture-uri-dark")
        .filter(|p| reprisefs::pictures::is_picture(std::path::Path::new(p)));
    let picture = match dark {
        Some(true) => dark_picture.or_else(|| picture("picture-uri")),
        _ => picture("picture-uri"),
    };
    let options = get(BACKGROUND, "picture-options").and_then(Variant::str);
    if options != Some("none")
        && let Some(path) = picture
    {
        let position = match options {
            Some("centered") => "center",
            Some("wallpaper") => "tile",
            Some("stretched") => "stretch",
            Some("scaled") => "fit",
            Some("spanned") => "span",
            _ => "fill",
        };
        out.push(Setting::Wallpaper { path, position });
    }
    if let Some(d) = dark {
        out.push(Setting::Dark(d));
    }

    if let Some(sources) = get(SOURCES, "sources").filter(|v| v.is_container()) {
        let (mut layouts, mut variants) = (Vec::new(), Vec::new());
        for s in sources.iter().filter_map(|s| s.get::<(String, String)>()) {
            match (s.0.as_str(), s.1.as_str()) {
                ("xkb", id) => {
                    let (l, v) = id.split_once('+').unwrap_or((id, ""));
                    layouts.push(l.to_string());
                    variants.push(v.to_string());
                }
                (kind, id) => {
                    out.push(other(
                        &tr!("import-input-method"),
                        &format!("{kind}: {id}"),
                        tr!("import-ime-why"),
                    ));
                }
            }
        }
        if !layouts.is_empty() {
            out.push(Setting::Layouts { layout: layouts.join(","), variant: variants.join(",") });
        }
    }
    if let Some(opts) = get(SOURCES, "xkb-options") {
        out.push(Setting::KbOptions(strs(opts).join(",")));
    }
    if let Some(b) = get(SOURCES, "per-window").and_then(Variant::get::<bool>) {
        out.push(Setting::LayoutPerWindow(b));
    }
    if get(KEYBOARD, "repeat").and_then(Variant::get::<bool>) == Some(false) {
        out.push(other(&tr!("import-key-repeat"), &tr!("displaypage-off"), super::no_setting()));
    }
    if let Some(ms) = get(KEYBOARD, "repeat-interval").and_then(num)
        && ms > 0.0
    {
        out.push(Setting::RepeatRate((1000.0 / ms).round() as i64));
    }
    if let Some(ms) = get(KEYBOARD, "delay").and_then(num) {
        out.push(Setting::RepeatDelay(ms.round() as i64));
    }

    out.extend(shortcuts(&keys).into_iter().map(Setting::Shortcut));

    for (dir, dev) in [(MOUSE, Device::Mouse), (TOUCHPAD, Device::Touchpad)] {
        if let Some(v) = get(dir, "speed").and_then(num) {
            out.push(Setting::Speed(dev, super::tenths(v)));
        }
        match get(dir, "accel-profile").and_then(Variant::str) {
            Some("flat") => out.push(Setting::Accel(dev, false)),
            Some("adaptive") => out.push(Setting::Accel(dev, true)),
            _ => {}
        }
        if let Some(b) = get(dir, "natural-scroll").and_then(Variant::get::<bool>) {
            out.push(Setting::Natural(dev, b));
        }
    }
    let mouse_left = get(MOUSE, "left-handed").and_then(Variant::get::<bool>);
    if let Some(b) = mouse_left {
        out.push(Setting::LeftHanded(Device::Mouse, b));
    }
    // The touchpad's "mouse", its default, follows the mouse's setting.
    let pad_left = match get(TOUCHPAD, "left-handed").and_then(Variant::str) {
        Some("left") => Some(true),
        Some("right") => Some(false),
        _ => mouse_left,
    };
    if let Some(b) = pad_left {
        out.push(Setting::LeftHanded(Device::Touchpad, b));
    }
    if let Some(ms) = get(MOUSE, "double-click").and_then(num) {
        out.push(Setting::DoubleClick(ms.round() as i64));
    }
    let touchpad_bool = |key: &str| get(TOUCHPAD, key).and_then(Variant::get::<bool>);
    if let Some(b) = touchpad_bool("tap-to-click") {
        out.push(Setting::TapToClick(b));
    }
    if let Some(b) = touchpad_bool("two-finger-scrolling-enabled") {
        out.push(Setting::TwoFingerScroll(b));
    }
    match get(TOUCHPAD, "tap-button-map").and_then(Variant::str) {
        Some("lrm") => out.push(Setting::TwoFingerTapRight(true)),
        Some("lmr") => out.push(Setting::TwoFingerTapRight(false)),
        _ => {}
    }
    if let Some(b) = touchpad_bool("disable-while-typing") {
        out.push(Setting::DisableWhileTyping(b));
    }
    match get(TOUCHPAD, "click-method").and_then(Variant::str) {
        Some("fingers") => out.push(Setting::ClickMethod("clickfinger")),
        Some("areas") => out.push(Setting::ClickMethod("areas")),
        Some("default") => out.push(Setting::ClickMethod("default")),
        _ => {}
    }
    match get(TOUCHPAD, "send-events").and_then(Variant::str) {
        Some("enabled") => {
            out.push(Setting::TouchpadEnabled(true));
            out.push(Setting::DisableWithMouse(false));
        }
        Some("disabled") => out.push(Setting::TouchpadEnabled(false)),
        Some("disabled-on-external-mouse") => {
            out.push(Setting::TouchpadEnabled(true));
            out.push(Setting::DisableWithMouse(true));
        }
        _ => {}
    }

    if let Some(f) = get(INTERFACE, "text-scaling-factor").and_then(num) {
        out.push(Setting::TextSize(super::percent(f * 100.0)));
    }
    if let Some(c) = get(INTERFACE, "clock-format").and_then(Variant::str) {
        let shown = if c == "12h" { &tr!("import-12-hour") } else { &tr!("import-24-hour") };
        out.push(other(&tr!("import-clock"), shown, super::clock_why()));
    }
    if let Some(t) = get(INTERFACE, "cursor-theme").and_then(Variant::str) {
        out.push(Setting::CursorTheme(t.to_string()));
    }
    if let Some(n) = get(INTERFACE, "cursor-size").and_then(num) {
        out.push(Setting::CursorSize(n.round() as i64));
    }
    if let Some(b) = get(INTERFACE, "enable-hot-corners").and_then(Variant::get::<bool>) {
        out.push(Setting::HotCorner(b));
    }
    for (key, what) in
        [("gtk-theme", tr!("import-gtk-theme")), ("icon-theme", tr!("import-icon-theme"))]
    {
        if let Some(t) = get(INTERFACE, key).and_then(Variant::str) {
            out.push(other(&what, t, super::look()));
        }
    }
    if let Some(f) = get(INTERFACE, "font-name").and_then(Variant::str) {
        out.push(other(&tr!("import-font"), f, super::look()));
    }
    if let Some(b) = get(WM, "button-layout").and_then(Variant::str) {
        out.push(other(&tr!("import-title-bar-buttons"), b, super::look()));
    }

    if let Some(b) = get(COLOR, "night-light-enabled").and_then(Variant::get::<bool>) {
        out.push(Setting::NightLight(b));
    }
    if let Some(k) = get(COLOR, "night-light-temperature").and_then(num) {
        out.push(Setting::NightTemperature(k.round() as i64));
    }
    let auto = get(COLOR, "night-light-schedule-automatic").and_then(Variant::get::<bool>);
    let from = get(COLOR, "night-light-schedule-from").and_then(num);
    let to = get(COLOR, "night-light-schedule-to").and_then(num);
    match (auto, from, to) {
        (Some(true), ..) => out.push(Setting::NightSchedule(None)),
        (_, Some(f), Some(t)) => out.push(Setting::NightSchedule(Some((hours(f), hours(t))))),
        _ => {}
    }

    let dynamic = get("org/gnome/mutter", "dynamic-workspaces").and_then(Variant::get::<bool>);
    if dynamic == Some(false)
        && let Some(n) = get(WM, "num-workspaces").and_then(num)
    {
        out.push(Setting::Desktops(n.round() as i64));
    }

    if let Some(apps) = get("org/gnome/shell", "favorite-apps") {
        for id in strs(apps) {
            let Some(id) = DesktopId::from_file_name(id) else {
                continue;
            };
            out.push(Setting::Favourite(Launcher::Id(id)));
        }
    }
    out
}
