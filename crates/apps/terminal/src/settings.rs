//! `$XDG_CONFIG_HOME/reprise/terminal.toml`: what the Options sheet sets.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use reprisekit::{ioerr, tr};
use serde::{Deserialize, Serialize};
use toml_edit::{ArrayOfTables, Table, Value, value};

pub const SCROLLBACK_MAX: usize = 100_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cursor {
    #[default]
    Block,
    Bar,
    Underline,
}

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
    /// Empty runs `$SHELL`, else the password database's shell.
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
    /// In percent; only where the frame is glass.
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
    reprisexdg::config_home().unwrap_or_default().join("reprise").join("terminal.toml")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    pub settings: Settings,
    /// The keys whose values do not read, which take their defaults.
    pub dropped: Vec<String>,
}

impl Loaded {
    /// The settings, with `live` for the values that do not read.
    pub fn over(&self, live: &Settings) -> Settings {
        overlay(&self.settings, live, &self.dropped.iter().cloned().collect())
    }
}

/// Why nothing of the settings file reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// It is no TOML from this line on, counted from 1.
    Line(usize),
    /// The system's reason, worded by [`ioerr::why`].
    File(String),
}

/// None when it is missing.
pub fn try_load(path: &Path) -> Result<Option<Loaded>, Unread> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Unread::File(ioerr::why(&e))),
    };
    let line = |at: usize| Unread::Line(1 + bytes.iter().take(at).filter(|b| **b == b'\n').count());
    let text = std::str::from_utf8(&bytes).map_err(|e| line(e.valid_up_to()))?;
    let table = text.parse::<toml::Table>().map_err(|e| line(e.span().map_or(0, |s| s.start)))?;
    let mut out = Loaded::default();
    let mut good = toml::Table::new();
    for (key, value) in table {
        let mut with = good.clone();
        with.insert(key.clone(), value);
        match with.clone().try_into() {
            Ok(s) => (out.settings, good) = (s, with),
            _ => out.dropped.push(key),
        }
    }
    out.settings.scrollback = out.settings.scrollback.min(SCROLLBACK_MAX);
    Ok(Some(out))
}

/// What a box says of a file at `path` that did not read whole.
pub fn told(path: &Path, read: &Result<Loaded, Unread>) -> Option<String> {
    let file = shown(path);
    let dropped = read.as_ref().map(|l| &l.dropped);
    let lost = match read {
        Ok(l) if l.dropped.is_empty() => return None,
        Ok(l) => tr!(
            "settings-dropped",
            file = file,
            count = l.dropped.len() as i64,
            keys = l.dropped.join(", ")
        ),
        Err(Unread::Line(n)) => tr!("settings-broken", file = file, line = *n as i64),
        Err(Unread::File(why)) => tr!("settings-unread", file = file, why = why.clone()),
    };
    log::warn!("{}: not read whole: {dropped:?}", path.display());
    let then = match read {
        Err(Unread::File(_)) => tr!("settings-unread-then"),
        _ => tr!("settings-kept"),
    };
    Some([lost, then].join("\n\n"))
}

pub fn shown(path: &Path) -> String {
    reprisefs::names::shown_line(&path.to_string_lossy(), usize::MAX)
}

/// [`try_load`], with the defaults for what cannot be read.
#[cfg(test)]
pub fn load(path: &Path) -> Settings {
    try_load(path).unwrap_or_default().unwrap_or_default().settings
}

/// The caller holds the file's lock, and keeps one that is no TOML: it is written anew.
pub fn save(path: &Path, s: &Settings) -> io::Result<()> {
    let old = match std::fs::read_to_string(path) {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::InvalidData) => {
            String::new()
        }
        read => read?,
    };
    let text = written(&old, s).or_else(|_| written("", s)).map_err(io::Error::other)?;
    repriseconf::write_atomic(path, &text)
}

/// `old` with the values of `s`: its comments stay, and a key it leaves out comes in only with
/// another value than the default.
fn written(old: &str, s: &Settings) -> Result<String, String> {
    let had: toml::Table = old.parse().unwrap_or_default();
    let (new, standard) = (table(s), table(&Settings::default()));
    let moved = |k: &str| had.get(k).or(standard.get(k)) != new.get(k);
    repriseconf::change(old, |doc| {
        for (k, v) in new.iter().filter(|(k, _)| moved(k)) {
            doc[k] = match k.as_str() {
                "profiles" => s.profiles.iter().map(row).collect::<ArrayOfTables>().into(),
                _ => value(v.to_string().parse::<Value>().map_err(|e| e.to_string())?),
            };
        }
        Ok(())
    })
}

fn row(p: &Profile) -> Table {
    [("name", &p.name), ("command", &p.command)].into_iter().map(|(k, v)| (k, value(v))).collect()
}

/// What was changed on the Options sheet, which may show older settings than the file now holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    keys: BTreeSet<String>,
    /// The settings before the change.
    shown: Settings,
    pub want: Settings,
}

impl Change {
    pub fn new(shown: Settings, want: Settings) -> Change {
        Change { keys: differing(&shown, &want), shown, want }
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn add(&mut self, later: Change) {
        self.shown = overlay(&later.shown, &self.shown, &self.keys);
        self.keys.extend(later.keys);
        self.want = later.want;
    }

    pub fn onto(&self, s: &Settings) -> Settings {
        overlay(s, &self.want, &self.keys)
    }

    /// Gives way to the values of `file` that came after it.
    pub fn yield_to(&mut self, file: &Settings) {
        let newer = differing(&self.shown, file);
        self.keys.retain(|k| !newer.contains(k));
    }

    /// Whether it replaces a value of `file` that the sheet did not show.
    pub fn hides(&self, file: &Settings) -> bool {
        !differing(&self.shown, file).is_disjoint(&self.keys)
    }
}

/// By their key in the settings file.
fn differing(a: &Settings, b: &Settings) -> BTreeSet<String> {
    let (a, b) = (table(a), table(b));
    let keys = a.keys().chain(b.keys());
    keys.filter(|k| a.get(*k) != b.get(*k)).cloned().collect()
}

/// `onto` with the fields named in `keys` taken from `from`.
fn overlay(onto: &Settings, from: &Settings, keys: &BTreeSet<String>) -> Settings {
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
    /// Logical px; none until the window was sized by hand.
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
    fn a_change_writes_its_own_key_and_leaves_the_rest_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("terminal.toml");
        let profile = "\n# mine\n[[profiles]]\nname = \"Top\"\ncommand = \"htop\"\n";
        std::fs::write(&p, format!("# read in the evening\nsize = 12 # points\n{profile}"))
            .unwrap();
        let change = |edit: &dyn Fn(&mut Settings)| {
            let mut s = load(&p);
            edit(&mut s);
            save(&p, &s).unwrap();
            assert_eq!(load(&p), s);
            std::fs::read_to_string(&p).unwrap()
        };
        let text = change(&|s| (s.size, s.blink) = (14, false));
        assert_eq!(
            text,
            format!("# read in the evening\nsize = 14 # points\nblink = false\n{profile}")
        );
        let more = Profile { name: "Log".into(), command: "journalctl -f".into() };
        let text = change(&|s| s.profiles.push(more.clone()));
        assert!(text.starts_with("# read in the evening\nsize = 14 # points"), "{text}");
        assert!(!change(&|s| s.profiles.clear()).contains("profiles"));
    }

    #[test]
    fn unknown_keys_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("terminal.toml");
        std::fs::write(&p, "scrollback = 500\ntab_colour = \"red\"\n[later]\nx = 1\n").unwrap();
        let s = load(&p);
        assert_eq!(s.scrollback, 500);
        assert_eq!(s.size, 10, "keys the file leaves out keep their default");
    }

    #[test]
    fn a_value_that_does_not_read_costs_only_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("terminal.toml");
        let profile = "[[profiles]]\nname = \"Top\"\ncommand = \"htop\"\n";
        for (bad, keys) in [
            ("size = 10.5", &["size"][..]),
            ("cursor = \"beam\"\nopacity = 300", &["cursor", "opacity"]),
        ] {
            std::fs::write(&p, format!("{bad}\nshell = \"/bin/zsh\"\n{profile}")).unwrap();
            let mut l = try_load(&p).unwrap().unwrap();
            l.dropped.sort();
            assert_eq!(l.dropped, keys);
            assert_eq!(l.settings.profiles.len(), 1, "{bad}");
            let read = Settings {
                shell: "/bin/zsh".into(),
                profiles: l.settings.profiles.clone(),
                ..Settings::default()
            };
            assert_eq!(l.settings, read, "{bad}");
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
            profiles: vec![Profile { name: "Top".into(), command: "htop".into() }],
        };
        save(&p, &s).unwrap();
        assert_eq!(load(&p), s);
    }

    #[test]
    fn a_broken_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("terminal.toml");
        assert_eq!(try_load(&p), Ok(None), "a missing file is no error");
        for text in [&b"scrollback = 500\nsize = = 3\n"[..], b"size = 9\nfont = \"\xe9\"\n"] {
            std::fs::write(&p, text).unwrap();
            assert_eq!(try_load(&p), Err(Unread::Line(2)));
        }
        assert_eq!(load(&p), Settings::default(), "startup runs on the defaults");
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
        State { window: Some((900, 500)) }.save(&p);
        assert_eq!(State::load(&p).window, Some((900, 500)));
        State { window: Some((3, 3)) }.save(&p);
        assert_eq!(
            State::load(&p).window,
            Some(repriseapp::MIN_SIZE),
            "a size below the floor is lifted to it"
        );
    }

    #[test]
    fn an_overlay_takes_only_the_named_fields() {
        let base = Settings::default();
        let want = Settings { size: 15, ..Settings::default() };
        let keys = differing(&base, &want);
        assert_eq!(keys, BTreeSet::from(["size".to_string()]));
        let file = Settings { scheme: "light".into(), scrollback: 300, ..Settings::default() };
        let merged = overlay(&file, &want, &keys);
        assert_eq!(merged, Settings { size: 15, ..file });
    }
}
