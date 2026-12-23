//! Keysyms by their xkb names, a key as its cap reads, the mouse triggers a chord may end in, and
//! a chord's English spelling in the user's language.

use std::ffi::{CString, c_char, c_int};
use std::sync::OnceLock;

const XKB_KEYSYM_CASE_INSENSITIVE: c_int = 1;

#[link(name = "xkbcommon")]
unsafe extern "C" {
    fn xkb_keysym_from_name(name: *const c_char, flags: c_int) -> u32;
    fn xkb_keysym_get_name(keysym: u32, buffer: *mut c_char, size: usize) -> c_int;
    fn xkb_keysym_to_lower(keysym: u32) -> u32;
    fn xkb_keysym_to_utf32(keysym: u32) -> u32;
}

pub fn key_known(name: &str) -> bool {
    let Ok(c) = CString::new(name) else {
        return false;
    };
    // SAFETY: `c` is a NUL-terminated string that outlives the call.
    unsafe { xkb_keysym_from_name(c.as_ptr(), XKB_KEYSYM_CASE_INSENSITIVE) != 0 }
}

pub fn key_name(sym: u32) -> Option<String> {
    let mut buf = [0 as c_char; 64];
    // SAFETY: xkb writes at most `buf.len()` bytes, NUL included, and
    // returns how many it wanted; -1 for an invalid keysym.
    let n = unsafe { xkb_keysym_get_name(xkb_keysym_to_lower(sym), buf.as_mut_ptr(), buf.len()) };
    if n <= 0 || n as usize >= buf.len() {
        return None;
    }
    // SAFETY: xkb NUL-terminated the name inside `buf`.
    let name = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
    name.to_str().ok().map(str::to_string)
}

pub fn keysym(name: &str) -> Option<u32> {
    let c = CString::new(name).ok()?;
    // SAFETY: `c` is a NUL-terminated string that outlives the call;
    // `xkb_keysym_to_lower` is a pure function on a keysym value.
    let sym = unsafe {
        xkb_keysym_to_lower(xkb_keysym_from_name(
            c.as_ptr(),
            XKB_KEYSYM_CASE_INSENSITIVE,
        ))
    };
    (sym != 0).then_some(sym)
}

/// Keysym `sym` as a key cap names it: a letter in capitals, a typed sign as
/// itself, a named key in words ("Page Down", "Print").
pub fn key_text(sym: u32) -> String {
    if let Some(c) = char::from_u32(sym).filter(|_| (0x21..=0x7e).contains(&sym)) {
        return c.to_ascii_uppercase().to_string();
    }
    let name = key_name(sym).unwrap_or_else(|| format!("{sym:#x}"));
    let fixed = match name.as_str() {
        "Return" | "return" => "Enter",
        "BackSpace" | "backspace" => "Backspace",
        "space" => "Space",
        "Escape" | "escape" => "Esc",
        "Sys_Req" | "sys_req" => "SysRq",
        "Prior" => "Page Up",
        "Next" => "Page Down",
        "Super_L" | "super_l" => "Left Super",
        "Super_R" | "super_r" => "Right Super",
        "Alt_L" | "alt_l" => "Left Alt",
        "Alt_R" | "alt_r" => "Right Alt",
        "Shift_L" | "shift_l" => "Left Shift",
        "Shift_R" | "shift_r" => "Right Shift",
        "Control_L" | "control_l" => "Left Ctrl",
        "Control_R" | "control_r" => "Right Ctrl",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.to_string();
    }
    let name = name.strip_prefix("XF86").unwrap_or(&name);
    // Underscores and case steps split words: "Page_Down", "AudioRaiseVolume".
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in name.chars() {
        if c == '_' {
            out.push(' ');
        } else {
            if c.is_uppercase() && prev.is_some_and(char::is_lowercase) {
                out.push(' ');
            }
            out.push(c);
        }
        prev = Some(c);
    }
    let mut chars = out.chars();
    chars
        .next()
        .map(|f| f.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The modifiers a chord's spelling may start with, each followed by "+".
const MODIFIERS: [&str; 4] = ["Ctrl", "Shift", "Alt", "Super"];

/// The shown names of a chord's words, the modifiers and the named keys, and the separator
/// between them. A word outside the table (a letter, a sign, F5) shows as written.
pub struct KeyNames<'a> {
    separator: String,
    words: Vec<(&'static str, String)>,
    /// A numbered mouse button ("Button 12") by its number.
    button: Box<dyn Fn(u32) -> String + Send + Sync + 'a>,
}

/// A [`KeyNames`] read through `$tr!("id")`: each id stays a literal scripts/i18n-check finds,
/// and a test can read a fixture catalog instead of reprisekit's strings.
macro_rules! key_names {
    ($tr:ident) => {
        KeyNames {
            separator: $tr!("key-separator"),
            words: vec![
                ("Ctrl", $tr!("key-ctrl")),
                ("Shift", $tr!("key-shift")),
                ("Alt", $tr!("key-alt")),
                ("Super", $tr!("key-super")),
                ("Del", $tr!("key-del")),
                ("Delete", $tr!("key-delete")),
                ("Ins", $tr!("key-ins")),
                ("Insert", $tr!("key-insert")),
                ("Enter", $tr!("key-enter")),
                ("Esc", $tr!("key-esc")),
                ("Escape", $tr!("key-escape")),
                ("Tab", $tr!("key-tab")),
                ("Space", $tr!("key-space")),
                ("Backspace", $tr!("key-backspace")),
                ("Home", $tr!("key-home")),
                ("End", $tr!("key-end")),
                ("PgUp", $tr!("key-pgup")),
                ("PgDn", $tr!("key-pgdn")),
                ("Page Up", $tr!("key-page-up")),
                ("Page Down", $tr!("key-page-down")),
                ("Left", $tr!("key-left")),
                ("Right", $tr!("key-right")),
                ("Up", $tr!("key-up")),
                ("Down", $tr!("key-down")),
                ("Plus", $tr!("key-plus")),
                ("Minus", $tr!("key-minus")),
                ("Print", $tr!("key-print")),
                ("Caps Lock", $tr!("key-caps-lock")),
                ("Num Lock", $tr!("key-num-lock")),
                ("Scroll Lock", $tr!("key-scroll-lock")),
                ("SysRq", $tr!("key-sysrq")),
                ("Pause", $tr!("key-pause")),
                ("Menu", $tr!("key-menu")),
                ("Left Ctrl", $tr!("key-left-ctrl")),
                ("Right Ctrl", $tr!("key-right-ctrl")),
                ("Left Alt", $tr!("key-left-alt")),
                ("Right Alt", $tr!("key-right-alt")),
                ("Left Shift", $tr!("key-left-shift")),
                ("Right Shift", $tr!("key-right-shift")),
                ("Left Super", $tr!("key-left-super")),
                ("Right Super", $tr!("key-right-super")),
                ("Audio Mute", $tr!("key-audio-mute")),
                ("Audio Raise Volume", $tr!("key-audio-raise-volume")),
                ("Audio Lower Volume", $tr!("key-audio-lower-volume")),
                ("Audio Mic Mute", $tr!("key-audio-mic-mute")),
                ("Audio Play", $tr!("key-audio-play")),
                ("Audio Pause", $tr!("key-audio-pause")),
                ("Audio Stop", $tr!("key-audio-stop")),
                ("Audio Prev", $tr!("key-audio-prev")),
                ("Audio Next", $tr!("key-audio-next")),
                ("Mon Brightness Up", $tr!("key-mon-brightness-up")),
                ("Mon Brightness Down", $tr!("key-mon-brightness-down")),
                ("Kbd Brightness Up", $tr!("key-kbd-brightness-up")),
                ("Kbd Brightness Down", $tr!("key-kbd-brightness-down")),
                ("Power Off", $tr!("key-power-off")),
                ("Sleep", $tr!("key-sleep")),
                ("Wheel Up", $tr!("key-wheel-up")),
                ("Wheel Down", $tr!("key-wheel-down")),
                ("Wheel Left", $tr!("key-wheel-left")),
                ("Wheel Right", $tr!("key-wheel-right")),
                ("Middle Button", $tr!("key-middle-button")),
                ("Back Button", $tr!("key-back-button")),
                ("Forward Button", $tr!("key-forward-button")),
            ],
            button: Box::new(|n| $tr!("key-button", n = i64::from(n))),
        }
    };
}

impl KeyNames<'_> {
    /// `english`, a chord as Reprise spells it ("Ctrl+Shift+N", "Ctrl++", "Del", or the held
    /// "Ctrl+" with no key yet), with each word and separator in these names.
    pub fn shown(&self, english: &str) -> String {
        let mut out = String::new();
        let mut rest = english;
        while let Some((m, after)) = MODIFIERS
            .iter()
            .find_map(|m| Some((*m, rest.strip_prefix(m)?.strip_prefix('+')?)))
        {
            out += &self.word(m);
            out += &self.separator;
            rest = after;
        }
        out + &self.word(rest)
    }

    fn word(&self, english: &str) -> String {
        if let Some(n) = english.strip_prefix("Button ")
            && let Ok(n) = n.parse()
        {
            return (self.button)(n);
        }
        self.words
            .iter()
            .find(|(e, _)| *e == english)
            .map_or(english, |(_, shown)| shown)
            .to_string()
    }
}

/// [`KeyNames::shown`] in the user's language. Menus' accelerators, the shortcut box and the key
/// sheet show chords through it; config and files keep the English spelling.
pub fn shown_chord(english: &str) -> String {
    static NAMES: OnceLock<KeyNames<'static>> = OnceLock::new();
    NAMES.get_or_init(|| key_names!(tr)).shown(english)
}

pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;
/// The first side button, Back; Forward is the next code and further buttons follow it.
pub const BTN_SIDE: u32 = 0x113;
/// The thumb buttons some mice report instead of the side and extra buttons.
const BTN_FORWARD: u32 = 0x115;
const BTN_BACK: u32 = 0x116;
/// The last button code a mouse reports (`BTN_MOUSE` + 15).
const BTN_LAST: u32 = 0x11f;

/// What a chord may end in besides a key: one notch of the wheel, or a mouse button by its evdev
/// code. Config names are `WheelUp`, `WheelDown`, `WheelLeft`, `WheelRight`, `Middle`, `Back`,
/// `Forward` and `Button12` to `Button20`; `Button2`, `Button8` and `Button9` name the middle,
/// back and forward buttons, `Button11` and `Button10` back and forward too, and `Button1` and
/// `Button3` the left and right ones, which never bind. A mouse's two codes for back (BTN_SIDE,
/// BTN_BACK) are one trigger, as are its two for forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mouse {
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
    Button(u32),
}

impl Mouse {
    /// The trigger config name `name` gives, in any case; None for a key.
    pub fn named(name: &str) -> Option<Mouse> {
        let n = name.to_ascii_lowercase();
        Some(match n.as_str() {
            "wheelup" => Mouse::WheelUp,
            "wheeldown" => Mouse::WheelDown,
            "wheelleft" => Mouse::WheelLeft,
            "wheelright" => Mouse::WheelRight,
            "middle" => Mouse::Button(BTN_MIDDLE),
            "back" => Mouse::Button(BTN_SIDE),
            "forward" => Mouse::Button(BTN_SIDE + 1),
            _ => {
                let x: u32 = n.strip_prefix("button")?.parse().ok()?;
                Mouse::Button(match x {
                    1 => BTN_LEFT,
                    2 => BTN_MIDDLE,
                    3 => BTN_RIGHT,
                    8.. if BTN_SIDE + (x - 8) <= BTN_LAST => one_code(BTN_SIDE + (x - 8)),
                    _ => return None,
                })
            }
        })
    }

    /// The button `code` is, when a mouse reports it.
    pub fn button(code: u32) -> Option<Mouse> {
        (BTN_LEFT..=BTN_LAST)
            .contains(&code)
            .then_some(Mouse::Button(one_code(code)))
    }

    /// The name config writes ([`Mouse::named`] reads it back).
    pub fn name(self) -> String {
        match self {
            Mouse::WheelUp => "WheelUp".into(),
            Mouse::WheelDown => "WheelDown".into(),
            Mouse::WheelLeft => "WheelLeft".into(),
            Mouse::WheelRight => "WheelRight".into(),
            Mouse::Button(BTN_MIDDLE) => "Middle".into(),
            Mouse::Button(BTN_SIDE) => "Back".into(),
            Mouse::Button(c) if c == BTN_SIDE + 1 => "Forward".into(),
            Mouse::Button(_) => format!("Button{}", self.number()),
        }
    }

    /// The trigger in English words, as a chord spells it ("Wheel Down", "Back Button").
    pub fn text(self) -> String {
        match self {
            Mouse::WheelUp => "Wheel Up".into(),
            Mouse::WheelDown => "Wheel Down".into(),
            Mouse::WheelLeft => "Wheel Left".into(),
            Mouse::WheelRight => "Wheel Right".into(),
            Mouse::Button(BTN_MIDDLE) => "Middle Button".into(),
            Mouse::Button(BTN_SIDE) => "Back Button".into(),
            Mouse::Button(c) if c == BTN_SIDE + 1 => "Forward Button".into(),
            Mouse::Button(_) => format!("Button {}", self.number()),
        }
    }

    /// Whether a chord may end in it: every trigger but the left and right buttons.
    pub fn bindable(self) -> bool {
        !matches!(self, Mouse::Button(BTN_LEFT | BTN_RIGHT))
    }

    /// The X11 button number: 1 left, 2 middle, 3 right, 8 back, 9 forward, then on.
    fn number(self) -> u32 {
        match self {
            Mouse::Button(BTN_LEFT) => 1,
            Mouse::Button(BTN_MIDDLE) => 2,
            Mouse::Button(BTN_RIGHT) => 3,
            Mouse::Button(c) => c.saturating_sub(BTN_SIDE) + 8,
            _ => 0,
        }
    }
}

/// `code`, with BTN_BACK and BTN_FORWARD read as the side and extra buttons.
fn one_code(code: u32) -> u32 {
    match code {
        BTN_BACK => BTN_SIDE,
        BTN_FORWARD => BTN_SIDE + 1,
        c => c,
    }
}

/// Whether keysym `sym` types a character.
pub fn types_char(sym: u32) -> bool {
    utf32(sym) != 0
}

/// The character keysym `sym` types, control characters aside.
pub fn typed_char(sym: u32) -> Option<char> {
    char::from_u32(utf32(sym)).filter(|c| !c.is_control())
}

fn utf32(sym: u32) -> u32 {
    // SAFETY: a pure function on a keysym value.
    unsafe { xkb_keysym_to_utf32(sym) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_are_the_lower_case_keysyms() {
        assert_eq!(key_name(0x42).as_deref(), Some("b"));
        assert_eq!(key_name(0x21).as_deref(), Some("exclam"));
        assert_eq!(key_name(0xff0d).as_deref(), Some("Return"));
        assert_eq!(key_name(0xffe9).as_deref(), Some("Alt_L"));
        assert_eq!(
            key_name(0x1008ff13).as_deref(),
            Some("XF86AudioRaiseVolume")
        );
    }

    #[test]
    fn caps_name_letters_signs_and_named_keys() {
        assert_eq!(key_text(0x62), "B");
        assert_eq!(key_text(0x3d), "=");
        assert_eq!(key_text(0xff0d), "Enter");
        assert_eq!(key_text(0xff08), "Backspace");
        assert_eq!(key_text(0xff55), "Page Up");
        assert_eq!(key_text(0xffe9), "Left Alt");
        assert_eq!(key_text(0x1008ff13), "Audio Raise Volume");
    }

    #[test]
    fn english_chords_show_as_spelled() {
        for c in [
            "Ctrl+Z",
            "Ctrl+Shift+N",
            "Ctrl++",
            "Ctrl+-",
            "Ctrl+Plus",
            "Alt+F4",
            "Alt+Enter",
            "Del",
            "F5",
            "Super",
            "Ctrl+",
            "Super+Shift+Page Up",
            "Shift+Left Alt",
            "Ctrl+Backspace",
            "Print",
            "Caps Lock",
            "Right Ctrl",
            "Audio Raise Volume",
            "Super+Shift+Escape",
        ] {
            assert_eq!(shown_chord(c), c);
        }
    }

    #[test]
    fn mouse_triggers_round_trip_by_name() {
        for name in [
            "WheelUp",
            "WheelDown",
            "WheelLeft",
            "WheelRight",
            "Middle",
            "Back",
            "Forward",
            "Button12",
            "Button20",
        ] {
            let m = Mouse::named(name).unwrap_or_else(|| panic!("{name} names a trigger"));
            assert_eq!(m.name(), name);
            assert!(m.bindable(), "{name}");
        }
        assert_eq!(Mouse::named("wheeldown"), Some(Mouse::WheelDown));
        assert_eq!(Mouse::named("Button2"), Some(Mouse::Button(BTN_MIDDLE)));
        assert_eq!(Mouse::named("Button8"), Some(Mouse::Button(BTN_SIDE)));
        assert_eq!(Mouse::named("button9"), Mouse::named("Forward"));
        assert_eq!(Mouse::named("Button10"), Mouse::named("Forward"));
        assert_eq!(Mouse::named("Button11"), Mouse::named("Back"));
        assert_eq!(Mouse::named("Button12"), Some(Mouse::Button(0x117)));
        assert_eq!(Mouse::button(0x116), Mouse::named("Back"), "BTN_BACK");
        assert_eq!(Mouse::button(0x115), Mouse::named("Forward"), "BTN_FORWARD");
        for name in [
            "Button0", "Button4", "Button7", "Button21", "Button", "b", "Left",
        ] {
            assert_eq!(Mouse::named(name), None, "{name}");
        }
        for name in ["Button1", "Button3"] {
            assert!(!Mouse::named(name).unwrap().bindable(), "{name}");
        }
        assert_eq!(Mouse::button(BTN_LEFT), Some(Mouse::Button(BTN_LEFT)));
        assert_eq!(
            Mouse::button(0x120),
            None,
            "a pen's touch is no mouse button"
        );
    }

    #[test]
    fn mouse_triggers_read_as_words() {
        assert_eq!(Mouse::WheelDown.text(), "Wheel Down");
        assert_eq!(Mouse::Button(BTN_SIDE).text(), "Back Button");
        assert_eq!(Mouse::Button(BTN_SIDE + 1).text(), "Forward Button");
        assert_eq!(Mouse::Button(BTN_MIDDLE).text(), "Middle Button");
        assert_eq!(Mouse::Button(0x117).text(), "Button 12");
        assert_eq!(
            shown_chord("Super+Ctrl+Wheel Down"),
            "Super+Ctrl+Wheel Down"
        );
        assert_eq!(shown_chord("Super+Button 12"), "Super+Button 12");
    }

    #[test]
    fn a_translation_names_modifiers_keys_and_the_separator() {
        use crate::i18n::Catalog;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/i18n-keys");
        let de = "de".parse().unwrap();
        let cat = Catalog::load(
            "reprisekit",
            include_str!("../locale/en.ftl"),
            &[de],
            &[dir],
        );
        macro_rules! fixture {
            ($id:literal $(, $name:ident = $value:expr)*) => {
                cat.tr_args($id, &[$((stringify!($name), crate::i18n::Value::from($value))),*])
            };
        }
        let names = key_names!(fixture);
        assert_eq!(names.shown("Ctrl+Z"), "Strg + Z");
        assert_eq!(names.shown("Ctrl+Shift+N"), "Strg + Umschalt + N");
        assert_eq!(names.shown("Ctrl++"), "Strg + +");
        assert_eq!(names.shown("Ctrl+Plus"), "Strg + Plus");
        assert_eq!(names.shown("Alt+Enter"), "Alt + Eingabe");
        assert_eq!(names.shown("Del"), "Entf");
        assert_eq!(
            names.shown("Super+Shift+Page Up"),
            "Super + Umschalt + Bild auf"
        );
        assert_eq!(names.shown("Ctrl+"), "Strg + ");
        assert_eq!(names.shown("Left Alt"), "Alt links");
        assert_eq!(names.shown("Print"), "Druck");
        assert_eq!(names.shown("F5"), "F5");
        assert_eq!(names.shown("Super+Button 12"), "Super + Maustaste 12");
        assert_eq!(
            names.shown("Esc"),
            "Esc",
            "a word the translation lacks is English"
        );
    }
}
