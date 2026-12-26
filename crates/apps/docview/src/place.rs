//! Where the [`KEPT`] documents closed last were left, in `$XDG_STATE_HOME/reprise/docview.toml`,
//! and the bars shown ([`Bars`]). A document whose size changed since opens at its first page. No
//! place is kept with `[privacy] recent_files` off or for a file in the temporary folder.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::view::Zoom;

pub(crate) const KEPT: usize = 100;

/// The place a document opens at when none is kept: its first page, fitted to the width.
pub(crate) const START: (usize, Zoom) = (0, Zoom::Width);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    path: String,
    size: u64,
}

#[derive(Debug)]
pub(crate) struct Store {
    pub(crate) file: PathBuf,
    /// The temporary folder, canonical: a file under it (an attachment) is not kept.
    pub(crate) temp: PathBuf,
    /// Whether `[privacy] recent_files` is on.
    pub(crate) recent: fn() -> bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    path: String,
    size: u64,
    /// From 0.
    page: u32,
    zoom: Zoom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Bars {
    pub(crate) status_bar: bool,
    /// The menu bar stays shown over the command bar.
    pub(crate) menu_bar: bool,
}

impl Default for Bars {
    fn default() -> Bars {
        Bars { status_bar: true, menu_bar: false }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Places {
    view: Bars,
    doc: Vec<Place>,
}

impl Store {
    pub(crate) fn session() -> Store {
        let temp = std::env::temp_dir();
        Store {
            file: repriseconf::statefile::path(repriseconf::statefile::DOCVIEW),
            temp: std::fs::canonicalize(&temp).unwrap_or(temp),
            recent: || repriseconf::current().recent_files,
        }
    }

    pub(crate) fn bars(&self) -> Bars {
        repriseconf::statefile::load::<Places>(&self.file).view
    }

    pub(crate) fn keep_bars(&self, was: Bars, now: Bars) {
        let [was, now] = [was, now].map(|view| Places { view, doc: Vec::new() });
        repriseconf::statefile::save_changes(&self.file, &was, &now);
    }

    /// None when the document's place is not kept.
    pub(crate) fn key(&self, path: &Path, size: u64) -> Option<Key> {
        if !(self.recent)() {
            return None;
        }
        let path = std::fs::canonicalize(path).ok()?;
        if path.starts_with(&self.temp) {
            return None;
        }
        Some(Key { path: path.into_os_string().into_string().ok()?, size })
    }

    pub(crate) fn find(&self, key: &Key) -> Option<(usize, Zoom)> {
        let places: Places = repriseconf::statefile::load(&self.file);
        let p = (places.doc.into_iter()).find(|p| p.path == key.path && p.size == key.size)?;
        let zoom = match p.zoom {
            Zoom::Ratio(r) if !(r.is_finite() && r > 0.0) => Zoom::Width,
            z => z,
        };
        Some((p.page as usize, zoom))
    }

    fn holds(&self, key: &Key) -> bool {
        let places: Places = repriseconf::statefile::load(&self.file);
        places.doc.iter().any(|p| p.path == key.path)
    }

    /// The place goes first in the file; at [`START`] it is removed instead, so documents only
    /// glanced at push out none.
    pub(crate) fn keep(&self, key: &Key, page: usize, zoom: Zoom) {
        let start = (page, zoom) == START;
        if !(self.recent)() || start && !self.holds(key) {
            return;
        }
        let written = repriseconf::edit_or_reset(&self.file, |text| -> std::io::Result<String> {
            let read = repriseconf::statefile::read_or_keep(&self.file, text)?;
            let mut places: Places = read.unwrap_or_default();
            places.doc.retain(|p| p.path != key.path);
            if !start {
                let place = Place {
                    path: key.path.clone(),
                    size: key.size,
                    page: u32::try_from(page).unwrap_or(u32::MAX),
                    zoom,
                };
                places.doc.insert(0, place);
                places.doc.truncate(KEPT);
            }
            toml::to_string(&places).map_err(std::io::Error::other)
        });
        if let Err(e) = written.flatten() {
            log::warn!("{}: could not keep the place: {e}", self.file.display());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn store(dir: &Path) -> Store {
        Store {
            file: dir.join("reprise").join("docview.toml"),
            temp: dir.join("tmp"),
            recent: || true,
        }
    }

    fn key(path: &str, size: u64) -> Key {
        Key { path: path.into(), size }
    }

    fn kept(s: &Store) -> Vec<String> {
        let places: Places = repriseconf::statefile::load(&s.file);
        places.doc.into_iter().map(|p| p.path).collect()
    }

    #[test]
    fn a_place_round_trips_by_path_and_size_and_the_file_keeps_the_latest() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        let a = key("/docs/a.pdf", 10);
        assert_eq!(s.find(&a), None, "no file yet");
        s.keep(&a, 122, Zoom::Ratio(1.5));
        s.keep(&key("/docs/b.pdf", 20), 3, Zoom::Page);
        assert_eq!(s.find(&a), Some((122, Zoom::Ratio(1.5))));
        assert_eq!(s.find(&key("/docs/a.pdf", 11)), None, "a file of another size");
        s.keep(&key("/docs/a.pdf", 11), 1, Zoom::Width);
        assert_eq!(s.find(&a), None, "the changed file's place took the old one's");
        for i in 0..KEPT {
            s.keep(&key(&format!("/docs/{i}.pdf"), 1), i + 1, Zoom::Width);
        }
        let paths = kept(&s);
        assert_eq!(paths.len(), KEPT);
        assert_eq!(paths[0], format!("/docs/{}.pdf", KEPT - 1));
        assert_eq!(s.find(&key("/docs/b.pdf", 20)), None, "the oldest went");
        let unread = "[[doc]]\npath = \"/docs/a.pdf\"\nzoom = \"Later\"\n";
        std::fs::write(&s.file, unread).unwrap();
        s.keep(&a, 1, Zoom::Page);
        assert_eq!(kept(&s), ["/docs/a.pdf"]);
        let copy = std::fs::read_to_string(s.file.with_file_name("docview.toml.bad")).unwrap();
        assert_eq!(copy, unread);
    }

    #[test]
    fn a_document_left_at_its_start_drops_its_place_and_pushes_out_none() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        s.keep(&key("/docs/a.pdf", 10), START.0, START.1);
        assert!(!s.file.exists(), "a place at its start with none kept writes nothing");
        s.keep(&key("/docs/a.pdf", 10), 4, Zoom::Page);
        s.keep(&key("/docs/b.pdf", 10), START.0, START.1);
        assert_eq!(kept(&s), ["/docs/a.pdf"]);
        s.keep(&key("/docs/a.pdf", 10), START.0, START.1);
        assert!(kept(&s).is_empty(), "a went back to its start");
    }

    #[test]
    fn nothing_is_kept_with_recent_files_off_or_for_a_file_in_the_temporary_folder() {
        let dir = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(dir.path()).unwrap();
        let mut s = store(&dir);
        std::fs::create_dir_all(&s.temp).unwrap();
        let (doc, attachment) = (dir.join("a.pdf"), s.temp.join("b.pdf"));
        std::fs::write(&doc, b"%PDF").unwrap();
        std::fs::write(&attachment, b"%PDF").unwrap();
        assert!(s.key(&attachment, 4).is_none(), "a file in the temporary folder");
        let k = s.key(&doc, 4).expect("a file elsewhere is kept");
        s.recent = || false;
        assert!(s.key(&doc, 4).is_none(), "recent files off");
        s.keep(&k, 3, Zoom::Page);
        assert!(!s.file.exists(), "recent files off writes nothing");
    }
}
