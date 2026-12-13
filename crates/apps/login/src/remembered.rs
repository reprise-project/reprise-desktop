use std::fs;
use std::io;
use std::path::Path;

use repriselogin::Interface;
use repriselogin::machine::ShownOutput;
use serde::{Deserialize, Serialize};

use crate::atomic;

pub const STATE_PATH: &str = "/var/lib/reprise-login/state.toml";

/// What the login screen offers first: the last user who logged in, the interface and outputs
/// last used at the console, and the login screen's High Contrast switch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Remembered {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_interface: Option<Interface>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "lenient"
    )]
    pub last_outputs: Vec<ShownOutput>,
    /// Set from the login screen; it outranks `[login] color_scheme` until switched back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub high_contrast: Option<bool>,
}

/// `last_outputs`, or none when they don't parse, so a bad layout costs only itself.
fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<ShownOutput>, D::Error> {
    let value = toml::Value::deserialize(d)?;
    Ok(value.try_into().unwrap_or_default())
}

impl Remembered {
    /// Reads the file at `path`; a missing or unreadable one gives nothing remembered.
    pub fn load(path: &Path) -> Remembered {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Remembered::default(),
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                return Remembered::default();
            }
        };
        let mut state: Remembered = toml::from_str(&text).unwrap_or_else(|e| {
            log::warn!("{}: {e}", path.display());
            Remembered::default()
        });
        if !ShownOutput::layout_ok(&state.last_outputs) {
            log::warn!("{}: last_outputs dropped", path.display());
            state.last_outputs.clear();
        }
        ShownOutput::floor(&mut state.last_outputs);
        state
    }

    /// Replaces `path` with the state, the file 0600 in a 0711 directory.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = toml::to_string(self).map_err(io::Error::other)?;
        atomic::replace(path, text.as_bytes(), 0o711, 0o600)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn remembered_round_trips_with_mode_0600() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.toml");
        assert_eq!(Remembered::load(&path), Remembered::default());
        let state = Remembered {
            last_user: Some("anna".into()),
            last_interface: Some(Interface::Blue),
            last_outputs: vec![ShownOutput {
                name: "eDP-1".into(),
                mode: repriselogin::machine::LoginMode {
                    width: 2880,
                    height: 1800,
                    refresh_mhz: Some(120_000),
                },
                quarters: 8,
                monitor: "BOE|0x0BCA|".into(),
            }],
            high_contrast: Some(true),
        };
        state.save(&path).unwrap();
        assert_eq!(Remembered::load(&path), state);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(names.len(), 1, "the temp file is renamed over the state");
    }

    #[test]
    fn bad_outputs_are_dropped_and_the_rest_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.toml");
        let head = "last_user = \"anna\"\nlast_interface = \"blue\"\n";
        let kept = Remembered {
            last_user: Some("anna".into()),
            last_interface: Some(Interface::Blue),
            last_outputs: Vec::new(),
            high_contrast: None,
        };
        for outputs in [
            "[[last_outputs]]\nname = \"DP-1\"\nquarters = 300\n\
             [last_outputs.mode]\nwidth = 1920\nheight = 1080\n",
            "[[last_outputs]]\nname = \"DP-1\"\nquarters = 4\n\
             [last_outputs.mode]\nwidth = 640\nheight = 480\n",
        ] {
            std::fs::write(&path, format!("{head}{outputs}")).unwrap();
            assert_eq!(Remembered::load(&path), kept, "{outputs}");
        }
    }

    #[test]
    fn a_high_contrast_switch_that_is_no_bool_leaves_nothing_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.toml");
        std::fs::write(&path, "high_contrast = \"High Contrast Black\"\n").unwrap();
        assert_eq!(Remembered::load(&path), Remembered::default());
        std::fs::write(&path, "high_contrast = false\n").unwrap();
        assert_eq!(Remembered::load(&path).high_contrast, Some(false));
    }
}
