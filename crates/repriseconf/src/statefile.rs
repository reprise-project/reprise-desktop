//! A program's own state between runs: a TOML file in `$XDG_STATE_HOME/reprise`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use toml_edit::DocumentMut;

pub const DOCVIEW: &str = "docview";
/// The key of [`DOCVIEW`]'s file that Clear Recent Items drops.
const PLACES: &str = "doc";

/// Clear Recent Items: empties the list `xbel` and Document Viewer's places, and deletes the
/// copies of either that did not read.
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
    let copies = [xbel, places].map(reprisefs::ops::delete_bad);
    listed.and(kept.map(drop)).and(copies.into_iter().collect())
}

/// Takes the top-level key `name` out of `path`. A file that is not TOML stays as it is.
pub fn drop_key(path: &Path, name: &str) -> std::io::Result<()> {
    let edited = crate::edit(path, |text| {
        let mut table = toml::from_str::<toml::Table>(text).map_err(|_| ())?;
        if table.remove(name).is_none() {
            return Ok(text.to_string());
        }
        toml::to_string(&table).map_err(|e| log::warn!("state: could not serialize: {e}"))
    });
    edited.map(drop)
}

pub fn path(name: &str) -> PathBuf {
    reprisexdg::state_home().unwrap_or_default().join("reprise").join(format!("{name}.toml"))
}

/// The state in `path`: the default when there is no file or, with a warning, one that does not
/// parse. After an error, logged here, [`save_changes`] from the default keeps what the file holds.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> std::io::Result<T> {
    let bytes = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        read => read.inspect_err(|e| log::warn!("{}: {e}", path.display()))?,
    };
    Ok(toml::from_slice(&bytes).unwrap_or_else(|e| {
        log::warn!("{}: ignoring the state: {e}", path.display());
        T::default()
    }))
}

/// `text`, which [`crate::edit_or_reset`] took from `path`. None when it does not read, once
/// [`reprisefs::ops::keep_bad`] has kept it.
pub fn read_or_keep<T: DeserializeOwned>(path: &Path, text: &str) -> std::io::Result<Option<T>> {
    let read = toml::from_str(text).ok().filter(|_| !text.is_empty());
    // A file that is not UTF-8 comes as no text.
    if read.is_none() && std::fs::metadata(path).is_ok_and(|m| m.len() > 0) {
        reprisefs::ops::keep_bad(path)?;
    }
    Ok(read)
}

/// Edits the document at `path`. One that does not read is kept beside it and starts over.
pub fn edit_document(path: &Path, edit: impl FnOnce(&mut DocumentMut)) -> std::io::Result<()> {
    crate::edit_or_reset(path, |text| {
        read_or_keep::<IgnoredAny>(path, text)?;
        let mut doc = text.parse().unwrap_or_default();
        edit(&mut doc);
        Ok(doc.to_string())
    })?
    .map(drop)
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
        Other(IgnoredAny),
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

/// Writes what `state` changed since `base`, what this process last read or wrote, so processes
/// sharing the file keep each other's changes. False when nothing was written.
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
            let merged = toml::to_string(&disk).map_err(std::io::Error::other)?;
            if toml::from_str::<T>(&merged).is_ok() {
                return Ok(merged);
            }
        }
        read_or_keep::<T>(path, text)?;
        toml::to_string(&ours).map_err(std::io::Error::other)
    })?
    .map(drop)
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
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("list.xbel.bad"), "/a.txt").unwrap();
        clear_recent_at(&dir.join("list.xbel"), &file).unwrap();
        assert!(!file.exists() && !dir.join("list.xbel.bad").exists());
        let view = "[view]\nstatus_bar = false\n";
        std::fs::write(&file, format!("{view}\n[[doc]]\npath = \"/a.pdf\"\n")).unwrap();
        for copy in ["docview.toml.bad", "docview.toml.bad-2"] {
            std::fs::write(file.with_file_name(copy), "/a.pdf").unwrap();
        }
        let no_list = &dir;
        assert!(clear_recent_at(no_list, &file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), view);
        let left = std::fs::read_dir(dir.join("reprise")).unwrap().flatten();
        let left: Vec<_> = left.map(|e| e.file_name()).collect();
        assert!(!left.iter().any(|n| n.to_string_lossy().contains("bad")), "{left:?}");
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
        assert_eq!(load::<Kept>(&path).unwrap(), Kept::default(), "no file yet");
        let kept = Kept { on: true, n: 3 };
        save(&path, &kept);
        assert_eq!(load::<Kept>(&path).unwrap(), kept);
        for bad in [&b"n = \"three\"\n"[..], b"n = 3 # \xff\n"] {
            std::fs::write(&path, bad).unwrap();
            assert_eq!(load::<Kept>(&path).unwrap(), Kept::default(), "a bad file is ignored");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_was_not_read_keeps_what_it_holds_beside_a_later_change() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("repriseconf-unread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("kept.toml");
        save(&path, &Kept { on: false, n: 3 });
        let mode = |mode| {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(0o000);
        let read = load::<Kept>(&path);
        assert_eq!(read.unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        let (base, now) = (Kept::default(), Kept { on: true, ..Kept::default() });
        assert!(!save_changes(&path, &base, &now), "nothing goes over it");
        mode(0o600);
        assert!(save_changes(&path, &base, &now));
        assert_eq!(load::<Kept>(&path).unwrap(), Kept { on: true, n: 3 });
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
        assert_eq!(load::<Shared>(&path).unwrap(), want);
        std::fs::write(&path, "mode = [").unwrap();
        assert!(save_changes(&path, &base, &a));
        assert_eq!(load::<Shared>(&path).unwrap(), a, "a broken file is replaced");
        let kept = |copy: &str| std::fs::read_to_string(dir.join(copy)).unwrap();
        assert_eq!(kept("shared.toml.bad"), "mode = [");
        let wrong = "mode = \"tiles\"\nsize = \"big\"\n";
        std::fs::write(&path, wrong).unwrap();
        assert_eq!(load::<Shared>(&path).unwrap(), Shared::default(), "a wrong type reads nothing");
        save_changes(&path, &base, &a);
        assert_eq!(load::<Shared>(&path).unwrap(), a, "a file with a wrong type is replaced");
        assert_eq!(kept("shared.toml.bad-2"), wrong);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
