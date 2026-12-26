//! A program's own state between runs: a TOML file in `$XDG_STATE_HOME/reprise`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const DOCVIEW: &str = "docview";
/// The key of [`DOCVIEW`]'s file that Clear Recent Items drops.
const PLACES: &str = "doc";

/// Clear Recent Items: empties the list `xbel` and Document Viewer's places.
pub fn clear_recent(xbel: &Path) -> std::io::Result<()> {
    clear_recent_at(xbel, &path(DOCVIEW))
}

/// Each also when the other fails. The places go under the lock [`crate::edit_or_reset`] takes, so
/// a viewer writing its list meanwhile cannot put the old list back.
fn clear_recent_at(xbel: &Path, places: &Path) -> std::io::Result<()> {
    let listed = reprisefs::recent::clear_at(xbel);
    let kept = crate::edit_or_reset(places, |text| {
        let mut state: toml::Table = text.parse().unwrap_or_default();
        state.remove(PLACES);
        toml::to_string(&state)
    });
    listed.and(kept.map(drop))
}

pub fn path(name: &str) -> PathBuf {
    reprisexdg::state_home().unwrap_or_default().join("reprise").join(format!("{name}.toml"))
}

/// The state in `path`: the default when the file can't be read, and, with a warning, when it
/// doesn't parse.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(text) = std::fs::read_to_string(path) else {
        return T::default();
    };
    toml::from_str(&text).unwrap_or_else(|e| {
        log::warn!("{}: ignoring the state: {e}", path.display());
        T::default()
    })
}

/// For `#[serde(deserialize_with = "...")]` on a state field: a value this build can't read (a
/// variant from a newer build, a hand edit) reads as the default, so it costs only itself.
pub fn or_default<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    d: D,
) -> Result<T, D::Error> {
    Ok(toml::Value::deserialize(d)?.try_into().unwrap_or_default())
}

/// For `#[serde(serialize_with = "...")]` on a set of names: a table, so [`save_changes`] keeps
/// each name another process added or removed.
pub fn keys_as_table<'a, K, S: Serializer>(keys: &'a K, s: S) -> Result<S::Ok, S::Error>
where
    &'a K: IntoIterator<Item = &'a String>,
{
    s.collect_map(keys.into_iter().map(|k| (k, true)))
}

/// [`keys_as_table`]'s table, or an older file's list of keys; empty for any other value.
pub fn table_keys<'de, D, K>(d: D) -> Result<K, D::Error>
where
    D: Deserializer<'de>,
    K: FromIterator<String>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Keys {
        Table(BTreeMap<String, bool>),
        Listed(Vec<String>),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Keys::deserialize(d)? {
        Keys::Table(keys) => (keys.into_iter()).filter_map(|(k, on)| on.then_some(k)).collect(),
        Keys::Listed(keys) => keys.into_iter().collect(),
        Keys::Other(_) => K::from_iter([]),
    })
}

/// Writes `state` to `path` with [`crate::write_atomic`], warning when it can't.
pub fn save<T: Serialize>(path: &Path, state: &T) {
    let written = toml::to_string(state)
        .map_err(std::io::Error::other)
        .and_then(|text| crate::write_atomic(path, &text));
    if let Err(e) = written {
        log::warn!("{}: could not write the state: {e}", path.display());
    }
}

/// Writes the keys of `state` that differ from `base` (the state this process last read or wrote)
/// over the file's, under [`crate::edit`]'s lock, so processes sharing the file keep each other's
/// changes. A missing, empty or unreadable file gets all of `state`. False when nothing was
/// written.
pub fn save_changes<T: Serialize + DeserializeOwned>(path: &Path, base: &T, state: &T) -> bool {
    let written = try_save_changes(path, base, state);
    if let Err(e) = &written {
        log::warn!("{}: could not write the state: {e}", path.display());
    }
    written.is_ok()
}

/// [`save_changes`] for a caller that tells why nothing was written.
pub fn try_save_changes<T: Serialize + DeserializeOwned>(
    path: &Path,
    base: &T,
    state: &T,
) -> std::io::Result<()> {
    let base = toml::Table::try_from(base).map_err(std::io::Error::other)?;
    let ours = toml::Table::try_from(state).map_err(std::io::Error::other)?;
    crate::edit_or_reset(path, |text| {
        if let Ok(mut disk) = text.parse::<toml::Table>()
            && !text.trim().is_empty()
        {
            merge(&mut disk, &base, &ours);
            let merged = toml::to_string(&disk)?;
            if toml::from_str::<T>(&merged).is_ok() {
                return Ok(merged);
            }
        }
        toml::to_string(&ours)
    })?
    .map_err(std::io::Error::other)?;
    Ok(())
}

fn merge(disk: &mut toml::Table, base: &toml::Table, ours: &toml::Table) {
    for (k, v) in ours {
        match (disk.get_mut(k), base.get(k), v) {
            (Some(toml::Value::Table(d)), Some(toml::Value::Table(b)), toml::Value::Table(o)) => {
                merge(d, b, o)
            }
            (_, b, _) if b == Some(v) => {}
            _ => {
                disk.insert(k.clone(), v.clone());
            }
        }
    }
    for gone in base.keys().filter(|k| !ours.contains_key(*k)) {
        disk.remove(gone);
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[test]
    fn clear_recent_drops_the_places_alone_even_when_the_list_stays_and_makes_no_file() {
        let dir = std::env::temp_dir().join(format!("repriseconf-clear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("reprise").join("docview.toml");
        clear_recent_at(&dir.join("list.xbel"), &file).unwrap();
        assert!(!file.exists(), "no file is made");
        let view = "[view]\nstatus_bar = false\n";
        std::fs::write(&file, format!("{view}\n[[doc]]\npath = \"/a.pdf\"\n")).unwrap();
        let no_list = &dir;
        assert!(clear_recent_at(no_list, &file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), view);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Kept {
        on: bool,
        n: u32,
    }

    #[test]
    fn state_round_trips_and_a_missing_or_broken_file_reads_as_the_default() {
        let dir = std::env::temp_dir().join(format!("repriseconf-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("reprise").join("kept.toml");
        assert_eq!(load::<Kept>(&path), Kept::default(), "no file yet");
        let kept = Kept { on: true, n: 3 };
        save(&path, &kept);
        assert_eq!(load::<Kept>(&path), kept);
        std::fs::write(&path, "n = \"three\"\n").unwrap();
        assert_eq!(load::<Kept>(&path), Kept::default(), "a bad file is ignored");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Shared {
        mode: String,
        size: (i32, i32),
        open: std::collections::BTreeMap<String, bool>,
    }

    #[test]
    fn two_writers_keep_each_others_changed_keys() {
        let dir = std::env::temp_dir().join(format!("repriseconf-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("shared.toml");
        let base = Shared {
            mode: "tiles".into(),
            size: (800, 600),
            open: [("Tasks".into(), true), ("Places".into(), true)].into(),
        };
        save(&path, &base);
        let mut a = base.clone();
        a.mode = "details".into();
        a.open.insert("Tasks".into(), false);
        let mut b = base.clone();
        b.size = (640, 480);
        b.open.remove("Places");
        save_changes(&path, &base, &a);
        save_changes(&path, &base, &b);
        let want = Shared {
            mode: "details".into(),
            size: (640, 480),
            open: [("Tasks".into(), false)].into(),
        };
        assert_eq!(load::<Shared>(&path), want);
        std::fs::write(&path, "mode = [").unwrap();
        assert!(save_changes(&path, &base, &a));
        assert_eq!(load::<Shared>(&path), a, "a broken file is replaced");
        std::fs::write(&path, "mode = \"tiles\"\nsize = \"big\"\n").unwrap();
        assert_eq!(load::<Shared>(&path), Shared::default(), "a wrong type reads nothing");
        save_changes(&path, &base, &a);
        assert_eq!(load::<Shared>(&path), a, "a file with a wrong type is replaced");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
