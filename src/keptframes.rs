//! Each app's last normal frame per set of screens (`outputset`), kept in
//! `$XDG_STATE_HOME/reprise/windows.toml`: a table per set, a table per app id inside it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::windowrules::Remembered;
use reprisebus::mutex::lock;

/// Per set of screens; the least recently stored go first.
pub const APPS_MAX: usize = 200;
/// The set stored to least recently goes first.
pub const SETS_MAX: usize = 16;
/// In bytes: a file name's most, so any app id a `.desktop` file can carry fits.
pub const KEY_MAX: usize = 255;
/// Under it is a placeholder a program maps for a moment before its main window, not a size anyone
/// chose.
pub const MIN_SIZE: (i32, i32) = (100, 50);

/// With when it was stored, counted up across the file.
type Stamped = (Remembered, u64);

/// Settings' import writes the file too (`State::reload_remembered`), and so does a second session
/// of the same person.
pub struct KeptFrames {
    pub path: PathBuf,
    sets: BTreeMap<String, BTreeMap<String, Stamped>>,
    clock: u64,
    /// The file as this session last read or wrote it: a save writes what changed since.
    known: Arc<Mutex<toml::Table>>,
}

pub fn path() -> PathBuf {
    crate::state::path().with_file_name("windows.toml")
}

impl KeptFrames {
    pub fn empty(path: PathBuf) -> KeptFrames {
        KeptFrames { path, sets: BTreeMap::new(), clock: 0, known: Arc::default() }
    }

    /// Drops only the entries that do not read, are too small or have too long a key.
    pub fn parse(path: PathBuf, text: &str) -> KeptFrames {
        let mut k = KeptFrames::empty(path);
        let table: toml::Table = match toml::from_str(text) {
            Ok(t) => t,
            Err(e) => {
                if !text.is_empty() {
                    log::warn!("window frames {}: {e}", k.path.display());
                }
                return k;
            }
        };
        *lock(&k.known) = table.clone();
        for (set, apps) in table {
            let toml::Value::Table(apps) = apps else {
                continue;
            };
            let apps: BTreeMap<String, Stamped> = (apps.into_iter())
                .filter(|(app, _)| app.len() <= KEY_MAX)
                .filter_map(|(app, v)| {
                    let toml::Value::Table(mut t) = v else {
                        return None;
                    };
                    let used = t.remove("used").and_then(|u| u.as_integer()).unwrap_or(0);
                    let frame: Remembered = t.try_into().ok().filter(worth_keeping)?;
                    Some((app, (frame, u64::try_from(used).unwrap_or(0))))
                })
                .collect();
            let newest = apps.values().map(|(_, u)| *u).max().unwrap_or(0);
            k.clock = k.clock.max(newest);
            if !apps.is_empty() {
                k.sets.insert(set, apps);
            }
        }
        k.cut();
        k
    }

    pub fn get(&self, set: &str, app: &str) -> Option<&Remembered> {
        self.sets.get(set)?.get(app).map(|(f, _)| f)
    }

    /// Whether the file needs writing. A frame not worth keeping leaves the kept one as it is.
    pub fn store(&mut self, set: &str, app: &str, frame: Remembered) -> bool {
        if !worth_keeping(&frame) || app.len() > KEY_MAX {
            return false;
        }
        let newest = self.newest_in(set);
        if let Some((f, u)) = self.sets.get(set).and_then(|a| a.get(app))
            && *f == frame
            && Some(*u) == newest
        {
            return false;
        }
        self.clock += 1;
        let apps = self.sets.entry(set.to_string()).or_default();
        apps.insert(app.to_string(), (frame, self.clock));
        self.cut();
        true
    }

    fn cut(&mut self) {
        for apps in self.sets.values_mut() {
            while apps.len() > APPS_MAX
                && let Some(oldest) = oldest(apps.iter().map(|(k, (_, u))| (k, *u)))
            {
                apps.remove(&oldest);
            }
        }
        let newest =
            |apps: &BTreeMap<String, Stamped>| apps.values().map(|(_, u)| *u).max().unwrap_or(0);
        while self.sets.len() > SETS_MAX
            && let Some(oldest) = oldest(self.sets.iter().map(|(k, a)| (k, newest(a))))
        {
            self.sets.remove(&oldest);
        }
    }

    fn newest_in(&self, set: &str) -> Option<u64> {
        self.sets.get(set)?.values().map(|(_, u)| *u).max()
    }

    pub fn clear(&mut self) {
        self.sets.clear();
    }

    fn table(&self) -> toml::Table {
        let mut table = toml::Table::new();
        for (set, apps) in &self.sets {
            let mut inner = toml::Table::new();
            for (app, (frame, used)) in apps {
                let Ok(mut t) = toml::Table::try_from(frame) else {
                    continue;
                };
                t.insert("used".into(), i64::try_from(*used).unwrap_or(i64::MAX).into());
                inner.insert(app.clone(), t.into());
            }
            table.insert(set.clone(), inner.into());
        }
        table
    }

    #[cfg(test)]
    pub fn text(&self) -> String {
        toml::to_string(&self.table()).unwrap()
    }

    pub fn save(&self, _: crate::state::Read) {
        let (path, known, ours) = (self.path.clone(), self.known.clone(), self.table());
        crate::state::run_in_order(move || {
            if crate::state::held(&path) {
                return;
            }
            let mut known = lock(&known);
            // Forgetting empties the file, also of what another session wrote.
            let saved = match ours.is_empty() {
                true => repriseconf::write_atomic(&path, ""),
                false => repriseconf::statefile::try_save_changes(&path, &*known, &ours),
            };
            match saved {
                Ok(()) => *known = ours,
                Err(e) => log::warn!("window frames: could not write {}: {e}", path.display()),
            }
        });
    }
}

/// A startup window with no title of its own (toolkits set the program's name first) and under
/// [`MIN_SIZE`]. `size` is known before placing for an X11 window only. It opens without a kept
/// frame, so it is not maximized for its moment on screen.
pub fn is_placeholder(app: &str, title: &str, size: Option<(i32, i32)>) -> bool {
    let untitled = title.is_empty() || title.eq_ignore_ascii_case(app);
    untitled && size.is_some_and(|(w, h)| w < MIN_SIZE.0 || h < MIN_SIZE.1)
}

fn worth_keeping(frame: &Remembered) -> bool {
    frame.width >= MIN_SIZE.0 && frame.height >= MIN_SIZE.1
}

fn oldest<'a>(stamps: impl Iterator<Item = (&'a String, u64)>) -> Option<String> {
    stamps.min_by_key(|(_, u)| *u).map(|(k, _)| k.clone())
}

#[cfg(test)]
mod tests;
