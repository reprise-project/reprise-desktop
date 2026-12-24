//! The machine settings in `MACHINE_CONFIG`: `[login]`, `[remote_desktop]` and `[[outputs]]`.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::Interface;

pub mod firstlayout;
mod outputs;
#[cfg(feature = "picture")]
mod picture;

pub use outputs::{
    LOGIN_SCREEN_MIN, LoginMode, LoginOutput, MAX_MONITOR, MAX_OUTPUTS, ShownOutput, Transform,
    monitor_ok, roomy,
};
#[cfg(feature = "picture")]
pub use picture::decode_picture;

pub const MACHINE_CONFIG: &str = "/etc/reprise/login.toml";
/// Where `reprise-login-settings` keeps the login screen's picture: root's, readable by all.
pub const BACKGROUND_PICTURE: &str = "/var/lib/reprise-login/background";
/// The largest background picture `reprise-login-settings` takes, in bytes.
pub const MAX_PICTURE: usize = 32 * 1024 * 1024;
/// The widest and tallest picture the helper takes, as `reprisekit::wallpaper::MAX_SIDE`.
pub const PICTURE_MAX_SIDE: u32 = 16384;
/// The most pixels the helper takes: a 48 MP phone photo fits, and decoding one this large stays
/// under 600 MiB, progressive JPEG included.
pub const PICTURE_MAX_PIXELS: u64 = 64_000_000;

/// Whether `head`, a file's first bytes, opens a PNG, JPEG or BMP: the kinds the helper takes.
pub fn picture_magic(head: &[u8]) -> bool {
    head.starts_with(b"\x89PNG\r\n\x1a\n")
        || head.starts_with(b"\xff\xd8\xff")
        || head.starts_with(b"BM")
}

/// The first line of a save request: `expect ` and the [`file_tag`] of the file the settings
/// were read from, so the helper replaces only that file.
const EXPECT: &str = "expect ";

/// A tag for the bytes of `MACHINE_CONFIG`, `none` while it is missing: FNV-1a, which tells a
/// file changed since it was read and stands against no forger.
pub fn file_tag(bytes: Option<&[u8]>) -> String {
    let Some(bytes) = bytes else {
        return "none".into();
    };
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// The line before a picture in a save request: `picture ` and its length in bytes.
const PICTURE: &str = "picture ";

/// A [`save_request`] taken apart.
#[derive(Debug, PartialEq, Eq)]
pub struct SaveRequest<'a> {
    pub tag: &'a str,
    /// A new picture for [`BACKGROUND_PICTURE`].
    pub picture: Option<&'a [u8]>,
    pub toml: &'a str,
}

/// What Settings sends `reprise-login-settings`: the expected tag, then a new background
/// picture after its length, then the settings as TOML.
pub fn save_request(tag: &str, toml: &str, picture: Option<&[u8]>) -> Vec<u8> {
    let mut out = format!("{EXPECT}{tag}\n").into_bytes();
    if let Some(p) = picture {
        out.extend_from_slice(format!("{PICTURE}{}\n", p.len()).as_bytes());
        out.extend_from_slice(p);
    }
    out.extend_from_slice(toml.as_bytes());
    out
}

/// The parts of a [`save_request`], or why `input` is none.
pub fn parse_save_request(input: &[u8]) -> Result<SaveRequest<'_>, String> {
    let no_tag = || "the settings do not say which file they replace".to_string();
    let (first, mut rest) = first_line(input).ok_or_else(no_tag)?;
    let tag = first.strip_prefix(EXPECT).ok_or_else(no_tag)?;
    let mut picture = None;
    if rest.starts_with(PICTURE.as_bytes()) {
        let cut = || "the picture is cut short".to_string();
        let (head, after) = first_line(rest).ok_or_else(cut)?;
        let len: usize = (head[PICTURE.len()..].parse()).map_err(|_| cut())?;
        if after.len() < len {
            return Err(cut());
        }
        picture = Some(&after[..len]);
        rest = &after[len..];
    }
    let toml = std::str::from_utf8(rest).map_err(|_| "the settings are not UTF-8".to_string())?;
    Ok(SaveRequest { tag, picture, toml })
}

/// `b`'s first line as text, and what follows its newline.
fn first_line(b: &[u8]) -> Option<(&str, &[u8])> {
    let at = b.iter().position(|&c| c == b'\n')?;
    Some((std::str::from_utf8(&b[..at]).ok()?, &b[at + 1..]))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineConfig {
    pub login: LoginConfig,
    pub remote: MachineRemote,
    /// What the login screen runs on each connector; one not listed runs its preferred mode at
    /// the scale a monitor of its size starts with.
    pub outputs: Vec<LoginOutput>,
}

/// `[login] background`: what the login screen shows behind it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Background {
    /// A built-in wallpaper's `reprise:` URI.
    Builtin(String),
    /// The picture at [`BACKGROUND_PICTURE`].
    Picture,
}

impl Background {
    fn parse(s: &str) -> Result<Background, String> {
        if s == BACKGROUND_PICTURE {
            return Ok(Background::Picture);
        }
        let builtin = s.strip_prefix("reprise:").is_some_and(|rest| {
            (1..=64).contains(&rest.len())
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"/-".contains(&b))
        });
        match builtin {
            true => Ok(Background::Builtin(s.into())),
            false => Err(format!(
                "\"{s}\" is neither a built-in wallpaper nor {BACKGROUND_PICTURE}"
            )),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Background::Builtin(uri) => uri,
            Background::Picture => BACKGROUND_PICTURE,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginConfig {
    /// `None` shows the login screen in the last interface used.
    pub interface: Option<Interface>,
    pub show_users: bool,
    pub autologin_user: Option<String>,
    /// Lets the login screen listen on a Wayland socket, for capture tools while testing.
    pub greeter_socket: bool,
    /// `None` shows the interface's own backdrop.
    pub background: Option<Background>,
    /// The login screen's transitions and busy ring.
    pub animation: bool,
    /// A scheme name as the session's `[appearance] color_scheme` holds it; `None` wears the
    /// interface's default. Only its form is checked here: the greeter knows each interface's
    /// schemes.
    pub color_scheme: Option<String>,
}

impl Default for LoginConfig {
    fn default() -> Self {
        LoginConfig {
            interface: None,
            show_users: true,
            autologin_user: None,
            greeter_socket: false,
            background: None,
            animation: true,
            color_scheme: None,
        }
    }
}

/// The group whose members may log in remotely where `login.toml` names no other; the packages
/// make it.
pub const REMOTE_GROUP: &str = "reprise-remote";

/// Remote logins to this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineRemote {
    pub enabled: bool,
    pub port: u16,
    /// Members of this group may log in remotely.
    pub group: String,
    pub max_sessions: u32,
    /// `None` never ends a disconnected session.
    pub end_disconnected_after_min: Option<u32>,
    /// Whether the front's TLS also offers X25519 and P-256 key exchange.
    pub allow_256_bit_key_exchange: bool,
}

impl Default for MachineRemote {
    fn default() -> Self {
        MachineRemote {
            enabled: false,
            port: 3389,
            group: REMOTE_GROUP.into(),
            max_sessions: 8,
            end_disconnected_after_min: None,
            allow_256_bit_key_exchange: false,
        }
    }
}

impl MachineConfig {
    /// Reads the settings, returning a warning for each value it could not use. Text that
    /// isn't TOML gives the defaults and its error as the one warning.
    pub fn parse(text: &str) -> (MachineConfig, Vec<String>) {
        Self::parse_toml(text).unwrap_or_else(|e| (MachineConfig::default(), vec![e]))
    }

    /// [`MachineConfig::parse`], failing with the error when `text` isn't TOML.
    pub fn parse_toml(text: &str) -> Result<(MachineConfig, Vec<String>), String> {
        Self::read(text, None)
    }

    /// [`MachineConfig::parse_toml`] for a reread while `last` runs: a `[login]` or
    /// `[remote_desktop]` key whose value can't be used keeps its value in `last` instead of
    /// taking its default, and so does such a table that isn't a table.
    pub fn parse_over(
        text: &str,
        last: &MachineConfig,
    ) -> Result<(MachineConfig, Vec<String>), String> {
        Self::read(text, Some(last))
    }

    fn read(
        text: &str,
        last: Option<&MachineConfig>,
    ) -> Result<(MachineConfig, Vec<String>), String> {
        let mut config = MachineConfig::default();
        let mut warnings = Vec::new();
        let table = text
            .parse::<toml::Table>()
            .map_err(|e| one_line(&e.to_string()))?;
        // `to_toml` writes every value that isn't its default, so a key it leaves out was at its
        // default in `last`.
        let base: toml::Table = last
            .and_then(|l| l.to_toml().parse().ok())
            .unwrap_or_default();
        let mut read = Section {
            table: &table,
            base: &base,
            warnings: &mut warnings,
        };
        read.apply(
            "login",
            &mut config.login,
            last.map(|l| &l.login),
            LoginConfig::set,
        );
        read.apply(
            "remote_desktop",
            &mut config.remote,
            last.map(|l| &l.remote),
            MachineRemote::set,
        );
        if let Some(outputs) = table.get("outputs") {
            config.outputs = outputs::parse(outputs, &mut warnings);
        }
        Ok((config, warnings))
    }

    pub fn to_toml(&self) -> String {
        let mut out = String::from("[login]\n");
        let l = &self.login;
        if let Some(i) = l.interface {
            line(&mut out, "interface", i.as_str());
        }
        line(&mut out, "show_users", l.show_users);
        if let Some(user) = &l.autologin_user {
            line(&mut out, "autologin_user", user.as_str());
        }
        line(&mut out, "greeter_socket", l.greeter_socket);
        if let Some(b) = &l.background {
            line(&mut out, "background", b.as_str());
        }
        if !l.animation {
            line(&mut out, "animation", false);
        }
        if let Some(s) = &l.color_scheme {
            line(&mut out, "color_scheme", s.as_str());
        }
        out.push_str("\n[remote_desktop]\n");
        let r = &self.remote;
        line(&mut out, "enabled", r.enabled);
        line(&mut out, "port", i64::from(r.port));
        line(&mut out, "group", r.group.as_str());
        line(&mut out, "max_sessions", i64::from(r.max_sessions));
        if let Some(min) = r.end_disconnected_after_min {
            line(&mut out, "end_disconnected_after", i64::from(min));
        }
        if r.allow_256_bit_key_exchange {
            line(&mut out, "allow_256_bit_key_exchange", true);
        }
        outputs::render(&mut out, &self.outputs);
        out
    }
}

/// One read of a file's tables, over `base`, the last settings as [`MachineConfig::to_toml`]
/// writes them (empty on a first read).
struct Section<'a> {
    table: &'a toml::Table,
    base: &'a toml::Table,
    warnings: &'a mut Vec<String>,
}

impl Section<'_> {
    /// Sets `into` from table `name`'s keys with `set`. A key it can't use takes its value in
    /// `base`, and a `name` that isn't a table leaves `into` as `last`.
    fn apply<S: Clone>(
        &mut self,
        name: &str,
        into: &mut S,
        last: Option<&S>,
        set: fn(&mut S, &str, &toml::Value) -> Result<(), String>,
    ) {
        let Some(keys) = section(self.table, name, self.warnings) else {
            if let Some(last) = last.filter(|_| self.table.contains_key(name)) {
                *into = last.clone();
            }
            return;
        };
        let base = self.base.get(name).and_then(toml::Value::as_table);
        for (key, value) in keys {
            let Err(w) = set(into, key, value) else {
                continue;
            };
            let kept = base
                .and_then(|b| b.get(key))
                .is_some_and(|v| set(into, key, v).is_ok());
            let keeps = if kept {
                "; it keeps its last value"
            } else {
                ""
            };
            self.warnings.push(format!("{name}.{key}: {w}{keeps}"));
        }
    }
}

fn section<'a>(
    table: &'a toml::Table,
    name: &str,
    warnings: &mut Vec<String>,
) -> Option<&'a toml::Table> {
    match table.get(name)? {
        toml::Value::Table(t) => Some(t),
        _ => {
            warnings.push(format!("{name}: expected a table"));
            None
        }
    }
}

/// A TOML parse error's heading and message, without its source snippet.
fn one_line(error: &str) -> String {
    let snippet = |l: &str| {
        let l = l
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .trim_start();
        l.is_empty() || l.starts_with('|')
    };
    let lines: Vec<_> = error.lines().filter(|l| !snippet(l)).collect();
    lines.join(": ")
}

fn line(out: &mut String, key: &str, value: impl Into<toml::Value>) {
    out.push_str(&format!("{key} = {}\n", value.into()));
}

/// `value` as an integer in `range`.
fn int<T: TryFrom<i64>>(value: &toml::Value, range: RangeInclusive<i64>) -> Result<T, String> {
    let toml::Value::Integer(n) = *value else {
        return Err("expected a number".into());
    };
    if !range.contains(&n) {
        return Err(format!(
            "{n} is not between {} and {}",
            range.start(),
            range.end()
        ));
    }
    T::try_from(n).map_err(|_| format!("{n} is out of range"))
}

fn boolean(value: &toml::Value) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| "expected true or false".into())
}

fn string(value: &toml::Value) -> Result<&str, String> {
    value.as_str().ok_or_else(|| "expected a string".into())
}

/// The longest `[login] color_scheme`, in bytes.
pub const MAX_SCHEME_NAME: usize = 64;

/// `s` when it has a scheme name's form: 1 to [`MAX_SCHEME_NAME`] bytes of ASCII letters, digits,
/// spaces and `#,-`, with no space at either end.
fn scheme_name(s: &str) -> Result<&str, String> {
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b" #,-".contains(&b);
    let ok = (1..=MAX_SCHEME_NAME).contains(&s.len()) && s.bytes().all(allowed) && s.trim() == s;
    match ok {
        true => Ok(s),
        false => Err(format!("{:?} is not a colour scheme's name", shown(s))),
    }
}

/// The start of `s`, cut at a character boundary, for a warning about it.
fn shown(s: &str) -> &str {
    let mut end = s.len().min(MAX_SCHEME_NAME);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

impl LoginConfig {
    fn set(&mut self, key: &str, value: &toml::Value) -> Result<(), String> {
        match key {
            "interface" => {
                let s = string(value)?;
                let i = Interface::parse(s)
                    .ok_or_else(|| format!("\"{s}\" is not classic, blue or glass"))?;
                self.interface = Some(i);
            }
            "show_users" => self.show_users = boolean(value)?,
            "animation" => self.animation = boolean(value)?,
            "greeter_socket" => self.greeter_socket = boolean(value)?,
            "autologin_user" => {
                let s = string(value)?;
                self.autologin_user = (!s.is_empty()).then(|| s.to_owned());
            }
            "background" => self.background = Some(Background::parse(string(value)?)?),
            "color_scheme" => self.color_scheme = Some(scheme_name(string(value)?)?.to_owned()),
            _ => return Err("unknown key".into()),
        }
        Ok(())
    }
}

impl MachineRemote {
    fn set(&mut self, key: &str, value: &toml::Value) -> Result<(), String> {
        match key {
            "enabled" => self.enabled = boolean(value)?,
            "port" => self.port = int(value, 1..=65535)?,
            "group" => {
                let s = string(value)?;
                if s.is_empty() {
                    return Err("expected a group name".into());
                }
                self.group = s.to_owned();
            }
            "max_sessions" => self.max_sessions = int(value, 1..=50)?,
            "end_disconnected_after" => {
                let min: u32 = int(value, 0..=10080)?;
                self.end_disconnected_after_min = (min > 0).then_some(min);
            }
            "allow_256_bit_key_exchange" => self.allow_256_bit_key_exchange = boolean(value)?,
            _ => return Err("unknown key".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_login_section() {
        let (config, warnings) = MachineConfig::parse(
            "[login]\ninterface = \"glass\"\nshow_users = false\nautologin_user = \"anna\"\n\
             greeter_socket = true\n",
        );
        assert_eq!(
            config.login,
            LoginConfig {
                interface: Some(Interface::Glass),
                show_users: false,
                autologin_user: Some("anna".into()),
                greeter_socket: true,
                background: None,
                animation: true,
                color_scheme: None,
            }
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_parse_error_is_one_line() {
        let (_, warnings) = MachineConfig::parse("[login]\nshow_users = \n");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        let line = &warnings[0];
        assert!(!line.contains('\n'), "{line}");
        assert!(line.starts_with("TOML parse error at line 2"), "{line}");
        assert!(!line.contains('|'), "{line}");
    }

    #[test]
    fn a_bad_interface_warns_and_falls_back() {
        let (config, warnings) =
            MachineConfig::parse("[login]\ninterface = \"aqua\"\nshow_users = false\n");
        assert_eq!(config.login.interface, None);
        assert!(!config.login.show_users, "the other keys still apply");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("aqua"), "{warnings:?}");
    }

    #[test]
    fn a_reread_keeps_the_last_value_of_a_key_it_cannot_use() {
        let (last, _) = MachineConfig::parse(
            "[login]\ninterface = \"blue\"\n\
             [remote_desktop]\nenabled = true\nport = 3390\nmax_sessions = 3\n",
        );
        let (config, warnings) = MachineConfig::parse_over(
            "[login]\ninterface = \"aqua\"\n\
             [remote_desktop]\nenabled = \"yes\"\nport = 3391\nmax_sessions = 0\n",
            &last,
        )
        .unwrap();
        assert!(config.remote.enabled, "a typo leaves remote logins on");
        assert_eq!(config.remote.port, 3391, "a good value applies");
        assert_eq!(config.remote.max_sessions, 3);
        assert_eq!(config.login.interface, Some(Interface::Blue));
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        assert!(
            warnings
                .iter()
                .all(|w| w.ends_with("; it keeps its last value")),
            "{warnings:?}"
        );

        let (config, _) =
            MachineConfig::parse_over("[remote_desktop]\nport = 3391\n", &last).unwrap();
        assert!(
            !config.remote.enabled,
            "a key taken out reads at its default"
        );
        let (config, _) = MachineConfig::parse_over("remote_desktop = 1\n", &last).unwrap();
        assert_eq!(
            config.remote, last.remote,
            "a table that is no table keeps the last"
        );
    }

    #[test]
    fn other_tables_are_ignored_silently() {
        let (config, warnings) = MachineConfig::parse("[appearance]\ninterface = \"glass\"\n");
        assert_eq!(config, MachineConfig::default());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn parses_every_key_and_defaults_the_rest() {
        let (config, warnings) = MachineConfig::parse(
            "[remote_desktop]\nenabled = true\nport = 3390\ngroup = \"rdp\"\nmax_sessions = 3\n\
             end_disconnected_after = 60\nallow_256_bit_key_exchange = true\n",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            config.remote,
            MachineRemote {
                enabled: true,
                port: 3390,
                group: "rdp".into(),
                max_sessions: 3,
                end_disconnected_after_min: Some(60),
                allow_256_bit_key_exchange: true,
            }
        );
        assert_eq!(config.login, LoginConfig::default());

        let (config, warnings) = MachineConfig::parse("");
        assert!(warnings.is_empty(), "{warnings:?}");
        let r = config.remote;
        assert_eq!(
            (r.enabled, r.port, r.group.as_str(), r.max_sessions),
            (false, 3389, "reprise-remote", 8)
        );
        assert_eq!(r.end_disconnected_after_min, None);
    }

    #[test]
    fn out_of_range_values_warn_and_keep_the_default() {
        let (config, warnings) = MachineConfig::parse(
            "[remote_desktop]\nport = 0\nmax_sessions = 0\nend_disconnected_after = -5\n",
        );
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        assert_eq!(config.remote, MachineRemote::default());

        let (config, warnings) = MachineConfig::parse(
            "[remote_desktop]\nport = 65536\nmax_sessions = 51\nend_disconnected_after = 10081\n",
        );
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        assert_eq!(config.remote, MachineRemote::default());

        let (config, warnings) = MachineConfig::parse(
            "[remote_desktop]\nport = 65535\nmax_sessions = 50\nend_disconnected_after = 10080\n",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            (config.remote.port, config.remote.max_sessions),
            (65535, 50)
        );
        assert_eq!(config.remote.end_disconnected_after_min, Some(10080));
    }

    #[test]
    fn zero_minutes_never_ends_a_disconnected_session() {
        let (config, warnings) =
            MachineConfig::parse("[remote_desktop]\nend_disconnected_after = 0\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(config.remote.end_disconnected_after_min, None);
    }

    #[test]
    fn wrong_types_and_unknown_keys_warn() {
        let (config, warnings) = MachineConfig::parse(
            "[remote_desktop]\nenabled = \"yes\"\nport = \"3390\"\ngroup = \"\"\nmode = 1\n",
        );
        assert_eq!(warnings.len(), 4, "{warnings:?}");
        assert_eq!(config.remote, MachineRemote::default());
        let (_, warnings) = MachineConfig::parse("remote_desktop = 1\n");
        assert_eq!(warnings, ["remote_desktop: expected a table"]);
    }

    #[test]
    fn to_toml_round_trips() {
        let c = MachineConfig {
            login: LoginConfig {
                interface: Some(Interface::Blue),
                show_users: false,
                autologin_user: Some("anna \"the admin\"".into()),
                greeter_socket: true,
                background: Some(Background::Builtin("reprise:tarn/dusk".into())),
                animation: false,
                color_scheme: Some("Red, White, and Blue".into()),
            },
            remote: MachineRemote {
                enabled: true,
                port: 3390,
                group: "rdp users".into(),
                max_sessions: 2,
                end_disconnected_after_min: Some(90),
                allow_256_bit_key_exchange: true,
            },
            outputs: vec![LoginOutput::named("DP-1")],
        };
        assert_eq!(MachineConfig::parse(&c.to_toml()), (c, vec![]));
        let d = MachineConfig::default();
        assert_eq!(MachineConfig::parse(&d.to_toml()), (d, vec![]));
    }

    #[test]
    fn to_toml_writes_login_then_remote_desktop_without_unset_values() {
        let text = MachineConfig::default().to_toml();
        let login = text.find("[login]").expect("a [login] table");
        let remote = text
            .find("[remote_desktop]")
            .expect("a [remote_desktop] table");
        assert!(login < remote, "{text}");
        for unset in [
            "interface",
            "autologin_user",
            "end_disconnected_after",
            "allow_256_bit_key_exchange",
            "background",
            "color_scheme",
            "outputs",
        ] {
            assert!(!text.contains(unset), "{text}");
        }
    }

    #[test]
    fn the_login_screen_animates_unless_animation_is_off() {
        assert!(MachineConfig::default().login.animation);
        let (config, errors) = MachineConfig::parse("[login]\nanimation = false\n");
        assert_eq!((config.login.animation, errors), (false, vec![]));
        assert!(config.to_toml().contains("animation = false"));
        assert!(
            !MachineConfig::default().to_toml().contains("animation"),
            "on is left out"
        );
    }

    #[test]
    fn the_color_scheme_is_a_scheme_name() {
        for name in [
            "High Contrast Black",
            "High Contrast #1",
            "Olive Green",
            "Red, White, and Blue",
        ] {
            let (config, warnings) =
                MachineConfig::parse(&format!("[login]\ncolor_scheme = \"{name}\"\n"));
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(config.login.color_scheme.as_deref(), Some(name));
            assert!(
                config
                    .to_toml()
                    .contains(&format!("color_scheme = \"{name}\"\n"))
            );
        }
    }

    #[test]
    fn a_malformed_color_scheme_warns_and_leaves_it_unset() {
        let long = "a".repeat(MAX_SCHEME_NAME + 1);
        let wide = "\u{e9}".repeat(MAX_SCHEME_NAME);
        for value in [
            "\"\"".to_string(),
            "\" High Contrast Black\"".into(),
            "\"High Contrast Black \"".into(),
            "\"High\\nContrast\"".into(),
            "\"High\\u0000Contrast\"".into(),
            "\"../../etc/passwd\"".into(),
            "\"Contr\u{e4}st\"".into(),
            format!("\"{long}\""),
            format!("\"{wide}\""),
            "1".into(),
            "true".into(),
            "[\"High Contrast Black\"]".into(),
            "{ name = \"High Contrast Black\" }".into(),
        ] {
            let (config, warnings) =
                MachineConfig::parse(&format!("[login]\ncolor_scheme = {value}\n"));
            assert_eq!(config.login.color_scheme, None, "{value}");
            assert_eq!(warnings.len(), 1, "{value}: {warnings:?}");
            assert!(
                warnings[0].starts_with("login.color_scheme: "),
                "{warnings:?}"
            );
            assert!(warnings[0].len() < 200, "{warnings:?}");
        }
        assert_eq!(
            MachineConfig::parse("[login]\ncolor_scheme = \"\"\n").1,
            ["login.color_scheme: \"\" is not a colour scheme's name"]
        );
    }

    #[test]
    fn a_reread_keeps_the_last_color_scheme_over_a_malformed_one() {
        let (last, _) = MachineConfig::parse("[login]\ncolor_scheme = \"High Contrast White\"\n");
        let (config, warnings) =
            MachineConfig::parse_over("[login]\ncolor_scheme = 7\n", &last).unwrap();
        assert_eq!(
            config.login.color_scheme.as_deref(),
            Some("High Contrast White")
        );
        assert_eq!(
            warnings,
            ["login.color_scheme: expected a string; it keeps its last value"]
        );
    }

    #[test]
    fn the_background_is_a_built_in_or_the_copied_picture() {
        let (config, warnings) =
            MachineConfig::parse(&format!("[login]\nbackground = \"{BACKGROUND_PICTURE}\"\n"));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(config.login.background, Some(Background::Picture));
        let (config, warnings) =
            MachineConfig::parse("[login]\nbackground = \"reprise:caustic/hue-200-dark\"\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            config.login.background,
            Some(Background::Builtin("reprise:caustic/hue-200-dark".into()))
        );
        for bad in [
            "/home/anna/sunset.jpg",
            "/var/lib/reprise-login/state.toml",
            "reprise:",
            "reprise:../../x",
            "file:///etc/shadow",
        ] {
            let (config, warnings) =
                MachineConfig::parse(&format!("[login]\nbackground = \"{bad}\"\n"));
            assert_eq!(warnings.len(), 1, "{bad}: {warnings:?}");
            assert_eq!(config.login.background, None, "{bad}");
        }
    }

    #[test]
    fn a_save_request_carries_its_tag_a_picture_and_the_settings() {
        let picture = b"\x89PNG\nnot text\n";
        let req = save_request("00ff", "[login]\nshow_users = false\n", Some(picture));
        assert_eq!(
            parse_save_request(&req),
            Ok(SaveRequest {
                tag: "00ff",
                picture: Some(picture),
                toml: "[login]\nshow_users = false\n",
            })
        );
        let req = save_request("none", "[login]\n", None);
        assert_eq!(req, b"expect none\n[login]\n");
        assert_eq!(parse_save_request(&req).unwrap().picture, None);
    }

    #[test]
    fn a_save_request_cut_short_or_without_its_tag_is_refused() {
        let req = save_request("00ff", "[login]\n", Some(b"0123456789"));
        let cut = &req[..req.len() - "[login]\n".len() - 3];
        assert_eq!(
            parse_save_request(cut),
            Err("the picture is cut short".into())
        );
        assert_eq!(
            parse_save_request(b"[login]\nshow_users = false\n"),
            Err("the settings do not say which file they replace".into())
        );
        assert_eq!(
            parse_save_request(b"expect none\n\xff"),
            Err("the settings are not UTF-8".into())
        );
    }
}
