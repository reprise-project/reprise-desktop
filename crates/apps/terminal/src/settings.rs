//! `$XDG_CONFIG_HOME/reprise/terminal.toml`: what the Options sheet sets.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The most scrollback lines a tab keeps.
pub const SCROLLBACK_MAX: usize = 100_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cursor {
    #[default]
    Block,
    Bar,
    Underline,
}

/// Where a window keeps its tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabPosition {
    /// A strip under the toolbar.
    #[default]
    Below,
    /// The title bar: each tab is a window of one caption tab group.
    Caption,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Empty runs the login shell from the password database.
    pub shell: String,
    /// Takes effect for windows opened after a change.
    pub tab_position: TabPosition,
    pub cursor: Cursor,
    pub blink: bool,
    pub scrollback: usize,
    /// Ask before a paste holding a line end goes to a program not in bracketed-paste mode.
    pub confirm_multiline_paste: bool,
    /// Empty picks the first installed of [`crate::FONTS`].
    pub font: String,
    /// The font's size at 100% text, in points.
    pub size: u32,
    pub scheme: String,
    pub see_through: bool,
    /// The see-through background's opacity, in percent.
    pub opacity: u8,
    pub profiles: Vec<Profile>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            shell: String::new(),
            tab_position: TabPosition::Below,
            cursor: Cursor::Block,
            blink: true,
            scrollback: 10_000,
            confirm_multiline_paste: true,
            font: String::new(),
            size: 10,
            scheme: "reprise".into(),
            see_through: false,
            opacity: 80,
            profiles: Vec::new(),
        }
    }
}

impl Settings {
    /// The font's size at 100% text, px.
    pub fn size_px(&self) -> u32 {
        reprisekit::controls::fontdlg::px(self.size)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    pub command: String,
}

pub fn path() -> PathBuf {
    reprisexdg::config_home()
        .unwrap_or_default()
        .join("reprise")
        .join("terminal.toml")
}

/// The settings in `path`, the defaults when it is missing; an error when it cannot be read or
/// does not parse.
pub fn try_load(path: &Path) -> Result<Settings, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str::<toml::Table>(&text)
            .map_err(|e| e.to_string())
            .and_then(upgraded)
            .and_then(|t| t.try_into::<Settings>().map_err(|e| e.to_string()))
            .map(|s| Settings {
                scrollback: s.scrollback.min(SCROLLBACK_MAX),
                ..s
            }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e.to_string()),
    }
}

/// `t` with its size in pixels (`size_px`) taken as the nearest size in points, unless it
/// names `size` too; an error when `size_px` is not a whole number.
fn upgraded(mut t: toml::Table) -> Result<toml::Table, String> {
    let Some(v) = t.remove("size_px") else {
        return Ok(t);
    };
    let Some(px) = v.as_integer() else {
        return Err(format!(
            "size_px: expected a whole number of pixels, found {v}"
        ));
    };
    if !t.contains_key("size") {
        let pt = (px.clamp(0, i64::from(u32::MAX)) * 72 + 48) / 96;
        t.insert("size".into(), toml::Value::Integer(pt));
    }
    Ok(t)
}

/// [`try_load`], with the defaults for a file that cannot be read.
#[cfg(test)]
pub fn load(path: &Path) -> Settings {
    try_load(path).unwrap_or_else(|e| {
        log::warn!("{}: {e}; running on the defaults", path.display());
        Settings::default()
    })
}

pub fn save(path: &Path, s: &Settings) -> io::Result<()> {
    let text = toml::to_string(s).map_err(io::Error::other)?;
    repriseconf::write_atomic(path, &text)
}

/// The fields `a` and `b` differ in, by their key in the settings file.
pub fn differing(a: &Settings, b: &Settings) -> BTreeSet<String> {
    let (a, b) = (table(a), table(b));
    let keys = a.keys().chain(b.keys());
    keys.filter(|k| a.get(*k) != b.get(*k)).cloned().collect()
}

/// `onto` with the fields named in `keys` taken from `from`.
pub fn overlay(onto: &Settings, from: &Settings, keys: &BTreeSet<String>) -> Settings {
    let (mut out, given) = (table(onto), table(from));
    for k in keys {
        match given.get(k) {
            Some(v) => out.insert(k.clone(), v.clone()),
            None => out.remove(k),
        };
    }
    toml::Value::Table(out).try_into().unwrap_or_else(|e| {
        log::warn!("settings do not merge ({e}); keeping the ones given");
        from.clone()
    })
}

fn table(s: &Settings) -> toml::Table {
    toml::Table::try_from(s).unwrap_or_default()
}

/// What the window keeps between runs, in `$XDG_STATE_HOME/reprise/terminal.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The client size, logical px; none until the window was sized by hand.
    pub window: Option<(i32, i32)>,
}

pub fn state_path() -> PathBuf {
    repriseconf::statefile::path("terminal")
}

impl State {
    pub fn load(path: &Path) -> State {
        let state: State = repriseconf::statefile::load(path);
        State {
            window: state
                .window
                .map(|(w, h)| (w.max(repriseapp::MIN_SIZE.0), h.max(repriseapp::MIN_SIZE.1))),
        }
    }

    pub fn save(&self, path: &Path) {
        repriseconf::statefile::save(path, self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let s = load(&dir.path().join("terminal.toml"));
        assert_eq!(s.scrollback, 10_000);
        assert_eq!(s.size, 10);
        assert_eq!(s.scheme, "reprise");
        assert!(!s.see_through);
        assert_eq!(s.tab_position, TabPosition::Below);
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn unknown_keys_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("terminal.toml");
        std::fs::write(
            &p,
            "scrollback = 500\ntab_colour = \"red\"\n[later]\nx = 1\n",
        )
        .unwrap();
        let s = load(&p);
        assert_eq!(s.scrollback, 500);
        assert_eq!(s.size, 10, "keys the file leaves out keep their default");
    }

    #[test]
    fn a_size_in_pixels_reads_as_points_and_is_written_as_points() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("terminal.toml");
        for (px, pt) in [(13, 10), (16, 12), (11, 8), (20, 15), (0, 0)] {
            std::fs::write(&p, format!("size_px = {px}\n")).unwrap();
            assert_eq!(load(&p).size, pt, "{px} px");
        }
        std::fs::write(&p, "size_px = 20\nsize = 9\n").unwrap();
        assert_eq!(load(&p).size, 9, "a size in points wins");
        std::fs::write(&p, "size_px = 16\n").unwrap();
        save(&p, &load(&p)).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(
            text.contains("size = 12") && !text.contains("size_px"),
            "{text}"
        );
    }

    #[test]
    fn a_size_in_pixels_that_is_not_whole_fails_to_load() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("terminal.toml");
        for px in ["13.5", "\"13\""] {
            std::fs::write(&p, format!("size_px = {px}\n")).unwrap();
            assert!(try_load(&p).is_err(), "size_px = {px}");
        }
    }

    #[test]
    fn scrollback_is_capped() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("terminal.toml");
        std::fs::write(&p, "scrollback = 999999999\n").unwrap();
        assert_eq!(load(&p).scrollback, SCROLLBACK_MAX);
    }

    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("reprise").join("terminal.toml");
        let s = Settings {
            shell: "/bin/zsh".into(),
            tab_position: TabPosition::Caption,
            cursor: Cursor::Bar,
            blink: false,
            scrollback: 2000,
            confirm_multiline_paste: false,
            font: "Iosevka".into(),
            size: 11,
            scheme: "light".into(),
            see_through: true,
            opacity: 60,
            profiles: vec![Profile {
                name: "Top".into(),
                command: "htop".into(),
            }],
        };
        save(&p, &s).unwrap();
        assert_eq!(load(&p), s);
    }

    #[test]
    fn a_broken_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("terminal.toml");
        assert_eq!(
            try_load(&p),
            Ok(Settings::default()),
            "a missing file is the defaults"
        );
        std::fs::write(&p, "scrollback = 500\nsize = [").unwrap();
        assert!(try_load(&p).is_err());
        assert_eq!(
            load(&p),
            Settings::default(),
            "startup runs on the defaults"
        );
    }

    #[test]
    fn save_replaces_the_file_whole() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("terminal.toml");
        std::fs::write(&p, "scrollback = 500\n").unwrap();
        let link = dir.path().join("link.toml");
        std::fs::hard_link(&p, &link).unwrap();
        save(&p, &Settings::default()).unwrap();
        assert_eq!(load(&p), Settings::default());
        assert_eq!(
            std::fs::read_to_string(&link).unwrap(),
            "scrollback = 500\n",
            "a reader holding the old file never sees it rewritten in place"
        );
    }

    #[test]
    fn window_size_in_state() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("reprise").join("terminal.toml");
        assert_eq!(State::load(&p), State::default(), "no file, no size");
        State {
            window: Some((900, 500)),
        }
        .save(&p);
        assert_eq!(State::load(&p).window, Some((900, 500)));
        State {
            window: Some((3, 3)),
        }
        .save(&p);
        assert_eq!(
            State::load(&p).window,
            Some(repriseapp::MIN_SIZE),
            "a size below the floor is lifted to it"
        );
    }

    #[test]
    fn an_overlay_takes_only_the_named_fields() {
        let base = Settings::default();
        let want = Settings {
            size: 15,
            ..Settings::default()
        };
        let keys = differing(&base, &want);
        assert_eq!(keys, BTreeSet::from(["size".to_string()]));
        let file = Settings {
            scheme: "light".into(),
            scrollback: 300,
            ..Settings::default()
        };
        let merged = overlay(&file, &want, &keys);
        assert_eq!(merged, Settings { size: 15, ..file });
    }
}
