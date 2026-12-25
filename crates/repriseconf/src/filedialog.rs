//! What each app's Open and Save As dialogs open with, in `$XDG_STATE_HOME/reprise/filedialog.toml`:
//! an [`Entry`] per app id (`""` for dialogs whose app is unknown). The programs write the folder,
//! the view and the sort, the compositor writes the [`Geometry`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub fn path() -> PathBuf {
    reprisexdg::state_home().unwrap_or_default().join("reprise").join("filedialog.toml")
}

/// The most apps the file keeps; writing another drops the one written longest ago.
pub const MOST_APPS: usize = 32;

/// `view` and `sort` by the names of `reprisekit::controls::filedlg::Remembered`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// Where a dialog was last confirmed.
    pub folder: Option<String>,
    pub view: Option<String>,
    pub sort: Option<String>,
    pub ascending: Option<bool>,
    pub hidden: Option<bool>,
    pub left: Option<i32>,
    pub top: Option<i32>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// When it was last written, in seconds.
    pub used: i64,
}

/// None of a text that is not TOML; an entry that does not read is left out.
pub fn parse(text: &str) -> BTreeMap<String, Entry> {
    let all: toml::Table = toml::from_str(text).unwrap_or_default();
    all.into_iter().filter_map(|(app, v)| Some((app, v.try_into().ok()?))).collect()
}

pub fn load(path: &Path) -> BTreeMap<String, Entry> {
    parse(&std::fs::read_to_string(path).unwrap_or_default())
}

/// Changes `app`'s entry under [`crate::edit`]'s lock, so that a program and the compositor writing
/// at once both keep theirs. A file that is not UTF-8 is replaced.
pub fn change(path: &Path, app: &str, edit: impl FnOnce(&mut Entry)) -> std::io::Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    crate::edit_or_reset(path, |old| changed(old, app, edit, now))?
        .map(drop)
        .map_err(std::io::Error::other)
}

fn changed(
    old: &str,
    app: &str,
    edit: impl FnOnce(&mut Entry),
    now: i64,
) -> Result<String, toml::ser::Error> {
    let mut all = parse(old);
    let entry = all.entry(app.to_string()).or_default();
    edit(entry);
    entry.used = now;
    let mut others: Vec<(i64, String)> =
        (all.iter()).filter(|(k, _)| *k != app).map(|(k, e)| (e.used, k.clone())).collect();
    others.sort();
    for (_, oldest) in others.iter().rev().skip(MOST_APPS - 1) {
        all.remove(oldest);
    }
    toml::to_string(&all)
}

/// What the user last did to an app's file dialogs: the frame's top-left in layout pixels where
/// they moved one, and the client size at 100% text size they gave one, the restored size when it
/// was maximized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Geometry {
    pub at: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
}

impl Geometry {
    pub fn with_size(self, size: (i32, i32), text_size: u32) -> Geometry {
        let ts = i64::from(text_size.max(1));
        let unscale = |v: i32| ((i64::from(v) * 100 + ts / 2) / ts) as i32;
        Geometry { size: Some((unscale(size.0), unscale(size.1))), ..self }
    }

    pub fn size_at(&self, text_size: u32) -> Option<(i32, i32)> {
        let ts = i64::from(text_size);
        let scale = |v: i32| ((i64::from(v) * ts + 50) / 100) as i32;
        self.size.map(|(w, h)| (scale(w), scale(h)))
    }

    /// Each pair only whole, the size only positive; None with neither.
    pub fn of(e: &Entry) -> Option<Geometry> {
        let g = Geometry {
            at: e.left.zip(e.top),
            size: e.width.zip(e.height).filter(|&(w, h)| w > 0 && h > 0),
        };
        (g != Geometry::default()).then_some(g)
    }

    pub fn put(self, e: &mut Entry) {
        if let Some((left, top)) = self.at {
            (e.left, e.top) = (Some(left), Some(top));
        }
        if let Some((width, height)) = self.size {
            (e.width, e.height) = (Some(width), Some(height));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("repriseconf-fd-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_save_over_a_file_that_is_not_utf8_replaces_it() {
        let dir = temp("bad");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("filedialog.toml");
        std::fs::write(&path, b"view = \"list\"\n\xff\xfe\n").unwrap();
        change(&path, "a", |e| e.sort = Some("size".into())).unwrap();
        assert_eq!(load(&path)["a"].sort.as_deref(), Some("size"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn viewed(view: &str) -> impl FnOnce(&mut Entry) {
        let view = view.to_string();
        move |e| e.view = Some(view)
    }

    #[test]
    fn a_change_keeps_the_entrys_other_keys_and_every_other_app() {
        let old = "[\"org.example.Editor\"]\nleft = 5\ntop = 6\nused = 11\n\n\
                   [\"reprise.notepad\"]\nascending = false\nfolder = \"/home/u/My \\\"Docs\\\"\"\n\
                   hidden = true\nused = 10\nview = \"details\"\n";
        let moved = Geometry { at: Some((1, 2)), size: None };
        let all = parse(&changed(old, "reprise.notepad", |e| moved.put(e), 12).unwrap());
        let editor = Entry { left: Some(5), top: Some(6), used: 11, ..Entry::default() };
        let notepad = Entry {
            folder: Some("/home/u/My \"Docs\"".into()),
            view: Some("details".into()),
            ascending: Some(false),
            hidden: Some(true),
            left: Some(1),
            top: Some(2),
            used: 12,
            ..Entry::default()
        };
        let want = [("org.example.Editor", editor), ("reprise.notepad", notepad)];
        assert_eq!(all, want.map(|(app, e)| (app.to_string(), e)).into());
    }

    #[test]
    fn a_value_that_does_not_read_costs_its_entry_and_a_key_outside_one_is_dropped() {
        let old = "view = \"list\"\nx = 3\n[a]\nview = \"list\"\nwidth = \"big\"\n[b]\nleft = 1\n";
        assert_eq!(parse(old).keys().collect::<Vec<_>>(), ["b"]);
        let new = parse(&changed(old, "", viewed("icons"), 7).unwrap());
        assert_eq!(new.keys().collect::<Vec<_>>(), ["", "b"]);
        assert_eq!(parse("view = "), BTreeMap::new());
    }

    #[test]
    fn past_the_most_apps_the_one_written_longest_ago_goes() {
        let mut text = String::new();
        for i in 0..MOST_APPS as i64 {
            text = changed(&text, &format!("app{i}"), viewed("list"), 100 - i).unwrap();
        }
        let apps = parse(&changed(&text, "new", viewed("list"), 0).unwrap());
        assert_eq!(apps.len(), MOST_APPS);
        assert!(apps.contains_key("new"));
        let last = format!("app{}", MOST_APPS - 1);
        assert!(!apps.contains_key(&last), "{last} was written longest ago");
    }

    #[test]
    fn a_geometry_reads_back_from_an_entry_and_half_a_pair_is_none() {
        let entry = |lines: &str| -> Entry { toml::from_str(lines).unwrap() };
        let both = Geometry { at: Some((-40, 120)), size: Some((700, 520)) };
        for g in [both, Geometry { at: None, ..both }, Geometry { size: None, ..both }] {
            let mut e = entry("view = \"details\"\nx = 20\ny = 30\n");
            assert_eq!(Geometry::of(&e), None, "no geometry yet");
            g.put(&mut e);
            assert_eq!((Geometry::of(&e), e.view.as_deref()), (Some(g), Some("details")));
        }
        let at = |lines: &str| Geometry::of(&entry(lines)).map(|g| (g.at, g.size));
        assert_eq!(at("left = 1\nwidth = 3\nheight = 4\n"), Some((None, Some((3, 4)))));
        for half in ["width = 3\n", "width = 0\nheight = 4\n"] {
            assert_eq!(at(half), None, "{half:?} is no size");
            assert_eq!(at(&format!("left = 1\ntop = 2\n{half}")), Some((Some((1, 2)), None)));
        }
    }

    #[test]
    fn geometry_keeps_the_size_in_100_percent_units() {
        let g = Geometry::default().with_size((800, 600), 150);
        assert_eq!(g.size, Some((533, 400)));
        assert_eq!(g.size_at(150), Some((800, 600)));
        assert_eq!(g.size_at(100), Some((533, 400)));
        let g = g.with_size((563, 419), 100);
        assert_eq!(g.size_at(100), Some((563, 419)));
    }

    #[test]
    fn two_writers_at_once_both_keep_their_keys() {
        let dir = temp("race");
        let file = dir.join("filedialog.toml");
        let rounds = 200;
        let go = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            s.spawn(|| {
                go.wait();
                for i in 0..rounds {
                    change(&file, "a", viewed(&format!("v{i}"))).unwrap();
                }
            });
            s.spawn(|| {
                go.wait();
                for i in 0..rounds {
                    change(&file, "a", |e| e.width = Some(i)).unwrap();
                }
            });
        });
        let (a, last) = (&load(&file)["a"], rounds - 1);
        assert_eq!((a.view.clone(), a.width), (Some(format!("v{last}")), Some(last)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
