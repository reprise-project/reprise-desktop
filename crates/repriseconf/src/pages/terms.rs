use super::{Lookup, Page};
use reprisekit::i18n::{Strings, Value};

pub(super) const SETTINGS_EN: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../apps/settings/locale/en.ftl"));

/// Settings' strings: a control's search term is the label its page draws.
pub(super) static SETTINGS: Strings = Strings::new("settings", SETTINGS_EN, cfg!(test));

/// Each labelled control on `p` as (control id, label as shown), the label drawn from settings'
/// message through `tr` with its access key dropped.
pub(super) fn of(p: Page, tr: Lookup) -> Vec<(&'static str, String)> {
    (ids(p).into_iter())
        .map(|(id, message)| {
            let label = tr(message, &args(message));
            (id, reprisekit::text::split_mnemonic(&label).0)
        })
        .collect()
}

/// The variables of `message`, valued as Settings draws them, less the user's name before Home.
fn args(message: &str) -> Vec<(&'static str, Value<'static>)> {
    let chord = |name, english| vec![(name, Value::from(reprisekit::keycap::shown_chord(english)))];
    match message {
        "label-window-switcher-switcher_style" | "label-window-switcher-switcher_desktop" => {
            chord("keys", "Alt+Tab")
        }
        "label-shortcuts-shortcut_overlay" => chord("super_key", "Super"),
        "label-privacy-clipboard_terminal_apps" => chord("keys", "Ctrl+Shift+V"),
        "label-text-and-keys-high_contrast_shortcut" => chord("keys", "Super+Alt+H"),
        "label-background-home" => vec![("owner", Value::from(""))],
        _ => Vec::new(),
    }
}

/// Controls drawn with another one's label: page, the control before it, its id, the message.
const SHARED: &[(Page, &str, &str, &str)] = &[
    (Page::Appearance, "dark_to", "classic_scheme", "label-appearance-glass_color"),
    (Page::Appearance, "dark_to", "blue_scheme", "label-appearance-glass_color"),
    (Page::Touchpad, "touchpad_speed", "touchpad_accel", "label-mouse-mouse_accel"),
    (
        Page::Touchpad,
        "two_finger_tap_right_click",
        "touchpad_left_handed",
        "label-mouse-mouse_left_handed",
    ),
    (
        Page::Touchpad,
        "two_finger_scroll",
        "touchpad_scroll_speed",
        "label-mouse-mouse_scroll_speed",
    ),
    (Page::LoginManager, "login_end_after", "login_print", "label-remote-desktop-print"),
    (
        Page::LoginManager,
        "login_end_after",
        "login_fingerprint",
        "label-remote-desktop-fingerprint",
    ),
];

/// Each labelled control on `p` as (control id, id of the settings message drawing its label), in
/// the order of the `label-PAGE-CONTROL` messages: the first one that a word matches wins.
pub(super) fn ids(p: Page) -> Vec<(&'static str, &'static str)> {
    let own = |l: &'static str| {
        let message = l.split_once(" =")?.0;
        let id = message.strip_prefix("label-")?.strip_prefix(p.name())?.strip_prefix('-')?;
        Some((id, message))
    };
    let mut ids = Vec::new();
    for (id, message) in SETTINGS_EN.lines().filter_map(own) {
        ids.push((id, message));
        ids.extend(SHARED.iter().filter(|s| (s.0, s.1) == (p, id)).map(|s| (s.2, s.3)));
    }
    ids
}
