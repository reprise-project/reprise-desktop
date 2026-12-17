//! Where each document was left, in `$XDG_STATE_HOME/reprise/docview.toml`: the page and zoom of
//! the [`KEPT`] documents closed last, the latest first. A document is known by its canonical
//! path and its size, so one whose size changed since opens at its first page. Nothing is kept
//! with `[privacy] recent_files` off, nor for a file in the temporary folder, and Clear Recent
//! Items empties the file.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::view::Zoom;

/// How many documents' places the file keeps.
pub(crate) const KEPT: usize = 100;

/// The place a document opens at when none is kept: its first page, fitted to the width.
pub(crate) const START: (usize, Zoom) = (0, Zoom::Width);

/// A document as the file knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    path: String,
    size: u64,
}

/// The file the places are kept in, and what keeps a document out of it.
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

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Places {
    doc: Vec<Place>,
}

impl Store {
    /// The session's store: `$XDG_STATE_HOME/reprise/docview.toml`.
    pub(crate) fn session() -> Store {
        let temp = std::env::temp_dir();
        Store {
            file: repriseconf::statefile::path(repriseconf::statefile::DOCVIEW),
            temp: std::fs::canonicalize(&temp).unwrap_or(temp),
            recent: || repriseconf::current().recent_files,
        }
    }

    /// The document at `path`, `size` bytes long; None when it is not kept: recent files are
    /// off, or its path does not resolve, lies in the temporary folder or is not UTF-8.
    pub(crate) fn key(&self, path: &Path, size: u64) -> Option<Key> {
        if !(self.recent)() {
            return None;
        }
        let path = std::fs::canonicalize(path).ok()?;
        if path.starts_with(&self.temp) {
            return None;
        }
        Some(Key {
            path: path.into_os_string().into_string().ok()?,
            size,
        })
    }

    /// The page and zoom kept for `key`.
    pub(crate) fn find(&self, key: &Key) -> Option<(usize, Zoom)> {
        let places: Places = repriseconf::statefile::load(&self.file);
        let p = (places.doc.into_iter()).find(|p| p.path == key.path && p.size == key.size)?;
        let zoom = match p.zoom {
            Zoom::Ratio(r) if !(r.is_finite() && r > 0.0) => Zoom::Width,
            z => z,
        };
        Some((p.page as usize, zoom))
    }

    /// Whether the file holds a place of `key`'s path.
    fn holds(&self, key: &Key) -> bool {
        let places: Places = repriseconf::statefile::load(&self.file);
        places.doc.iter().any(|p| p.path == key.path)
    }

    /// Keeps `page` and `zoom` as `key`'s place, first, in place of any older place of its path;
    /// at [`START`] its place goes, so documents only glanced at push out none.
    pub(crate) fn keep(&self, key: &Key, page: usize, zoom: Zoom) {
        let start = (page, zoom) == START;
        if !(self.recent)() || start && !self.holds(key) {
            return;
        }
        let written = repriseconf::edit_or_reset(&self.file, |text| {
            let mut places: Places = toml::from_str(text).unwrap_or_default();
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
            toml::to_string(&places)
        });
        if let Err(e) = written.and_then(|r| r.map(drop).map_err(std::io::Error::other)) {
            log::warn!("{}: could not keep the place: {e}", self.file.display());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A store in `dir` with recent files on, its temporary folder `dir/tmp`.
    pub(crate) fn store(dir: &Path) -> Store {
        Store {
            file: dir.join("reprise").join("docview.toml"),
            temp: dir.join("tmp"),
            recent: || true,
        }
    }

    fn key(path: &str, size: u64) -> Key {
        Key {
            path: path.into(),
            size,
        }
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
        assert_eq!(
            s.find(&key("/docs/a.pdf", 11)),
            None,
            "a file of another size"
        );
        s.keep(&key("/docs/a.pdf", 11), 1, Zoom::Width);
        assert_eq!(
            s.find(&a),
            None,
            "the changed file's place took the old one's"
        );
        for i in 0..KEPT {
            s.keep(&key(&format!("/docs/{i}.pdf"), 1), i + 1, Zoom::Width);
        }
        let paths = kept(&s);
        assert_eq!(paths.len(), KEPT);
        assert_eq!(paths[0], format!("/docs/{}.pdf", KEPT - 1));
        assert_eq!(s.find(&key("/docs/b.pdf", 20)), None, "the oldest went");
    }

    #[test]
    fn a_document_left_at_its_start_drops_its_place_and_pushes_out_none() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        s.keep(&key("/docs/a.pdf", 10), START.0, START.1);
        assert!(
            !s.file.exists(),
            "a place at its start with none kept writes nothing"
        );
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
        assert!(
            s.key(&attachment, 4).is_none(),
            "a file in the temporary folder"
        );
        let k = s.key(&doc, 4).expect("a file elsewhere is kept");
        s.recent = || false;
        assert!(s.key(&doc, 4).is_none(), "recent files off");
        s.keep(&k, 3, Zoom::Page);
        assert!(!s.file.exists(), "recent files off writes nothing");
    }
}
