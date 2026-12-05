//! The pictures of the open picture's folder, in name order or the order of the Explorer window
//! that opened it, and which one shows.

use reprisekit::controls::shellview::{Field, SortBy};
use reprisekit::tr;
use std::path::{Path, PathBuf};

/// The order [`list`] puts a folder in: a Details field and whether ascending.
pub type Order = (Field, bool);

/// Natural name order, unless a launch named another ([`Field::from_sort_arg`]).
pub const BY_NAME: Order = (Field::Name, true);

/// Where a step goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Previous,
    Next,
    First,
    Last,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    pub pictures: Vec<PathBuf>,
    pub at: usize,
}

impl Folder {
    /// `path` alone, until its folder's listing lands.
    pub fn of(path: PathBuf) -> Folder {
        Folder {
            pictures: vec![path],
            at: 0,
        }
    }

    pub fn current(&self) -> Option<&Path> {
        self.pictures.get(self.at).map(PathBuf::as_path)
    }

    /// The folder listed as `pictures`, still on the picture that shows; one the listing missed
    /// (renamed, or not a picture by name) keeps its place in name order.
    pub fn listed(&mut self, mut pictures: Vec<PathBuf>) {
        let Some(current) = self.current().map(Path::to_path_buf) else {
            self.pictures = pictures;
            self.at = 0;
            return;
        };
        let at = match pictures.iter().position(|p| *p == current) {
            Some(i) => i,
            None => {
                let i = pictures.partition_point(|p| by_name(p, &current).is_lt());
                pictures.insert(i, current);
                i
            }
        };
        self.pictures = pictures;
        self.at = at;
    }

    /// `path`, a picture just written, joins the list in name order when it sits in the folder
    /// being browsed and [`list`] would list it; the current picture stays current.
    pub fn add(&mut self, path: &Path) {
        let Some(current) = self.current().map(Path::to_path_buf) else {
            return;
        };
        if path.parent() != current.parent()
            || hidden(path)
            || self.pictures.iter().any(|p| p == path)
        {
            return;
        }
        let i = (self.pictures).partition_point(|p| by_name(p, path).is_lt());
        self.pictures.insert(i, path.to_path_buf());
        if i <= self.at {
            self.at += 1;
        }
    }

    /// Move along the folder; wraps from the last to the first and back, as a slideshow does.
    /// True when another picture is current.
    pub fn step(&mut self, step: Step) -> bool {
        let n = self.pictures.len();
        if n == 0 {
            return false;
        }
        let to = match step {
            Step::Previous => (self.at + n - 1) % n,
            Step::Next => (self.at + 1) % n,
            Step::First => 0,
            Step::Last => n - 1,
        };
        std::mem::replace(&mut self.at, to) != to
    }

    /// The current picture is gone: the next one shows, or the one before when it was the last.
    pub fn remove_current(&mut self) {
        if self.at < self.pictures.len() {
            self.pictures.remove(self.at);
        }
        self.at = self.at.min(self.pictures.len().saturating_sub(1));
    }

    /// "3 of 12".
    pub fn position(&self) -> String {
        tr!(
            "position",
            at = (self.at + 1).to_string(),
            count = self.pictures.len().to_string()
        )
    }
}

fn name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn hidden(p: &Path) -> bool {
    p.file_name()
        .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
}

fn by_name(a: &Path, b: &Path) -> std::cmp::Ordering {
    reprisekit::names::natural_cmp(&name(a), &name(b)).then_with(|| a.cmp(b))
}

/// The pictures straight inside `dir` that the viewer decodes, hidden files left out; none when
/// it cannot be read. They go by `order`'s field as Explorer sorts it, then in natural name order
/// ("img9" before "img10", case ignored), all of it reversed for a descending order.
pub fn list(dir: &Path, (field, asc): Order) -> Vec<PathBuf> {
    let globs = match field {
        Field::Kind => reprisefs::apps::mime_globs(),
        _ => reprisefs::apps::MimeDb::empty(),
    };
    let Ok(items) = reprisefs::listing::try_read_dir(dir, &globs) else {
        return Vec::new();
    };
    let mut out: Vec<(SortBy, reprisekit::names::NaturalKey, PathBuf)> = (items.into_iter())
        .filter(|it| !hidden(&it.path))
        .filter(|it| repriseapp::decode::is_image(&it.path) && it.path.is_file())
        .map(|mut it| {
            it.describe(&globs);
            let by = SortBy::file(field, false, it.size, &it.kind, it.modified);
            (by, reprisekit::names::natural_key(&it.name), it.path)
        })
        .collect();
    out.sort();
    if !asc {
        out.reverse();
    }
    out.into_iter().map(|(_, _, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names
            .iter()
            .map(|n| PathBuf::from(format!("/home/u/Pictures/{n}")))
            .collect()
    }

    #[test]
    fn a_folder_lists_its_pictures_in_natural_name_order() {
        let dir = tempfile::tempdir().unwrap();
        for n in [
            "img10.png",
            "Img9.JPG",
            "beach.webp",
            "notes.txt",
            ".hidden.png",
            "img2.gif",
        ] {
            std::fs::write(dir.path().join(n), b"").unwrap();
        }
        std::fs::create_dir(dir.path().join("sub.png")).unwrap();
        let names: Vec<String> = list(dir.path(), BY_NAME).iter().map(|p| name(p)).collect();
        assert_eq!(names, ["beach.webp", "img2.gif", "Img9.JPG", "img10.png"]);
    }

    #[test]
    fn a_folder_lists_in_the_order_it_was_launched_with() {
        let dir = tempfile::tempdir().unwrap();
        for (n, len) in [("b.png", 3), ("a.png", 1), ("c.jpg", 2), ("d.png", 2)] {
            std::fs::write(dir.path().join(n), vec![0; len]).unwrap();
        }
        let names = |order: Order| -> Vec<String> {
            list(dir.path(), order).iter().map(|p| name(p)).collect()
        };
        assert_eq!(
            names((Field::Name, false)),
            ["d.png", "c.jpg", "b.png", "a.png"]
        );
        assert_eq!(
            names((Field::Size, true)),
            ["a.png", "c.jpg", "d.png", "b.png"]
        );
        assert_eq!(
            names((Field::Size, false)),
            ["b.png", "d.png", "c.jpg", "a.png"]
        );
    }

    #[test]
    fn the_listing_keeps_the_picture_shown_current() {
        let mut f = Folder::of(PathBuf::from("/home/u/Pictures/b.png"));
        f.listed(paths(&["a.png", "b.png", "c.png"]));
        assert_eq!((f.at, f.position()), (1, "2 of 3".to_string()));
        let mut f = Folder::of(PathBuf::from("/home/u/Pictures/b.svg"));
        f.listed(paths(&["a.png", "c.png"]));
        assert_eq!(f.pictures, paths(&["a.png", "b.svg", "c.png"]));
        assert_eq!(f.at, 1);
    }

    #[test]
    fn a_saved_picture_joins_in_name_order_and_a_hidden_one_does_not() {
        let mut f = Folder {
            pictures: paths(&["b.png", "c.png"]),
            at: 1,
        };
        f.add(&paths(&["a.png"])[0]);
        assert_eq!(f.pictures, paths(&["a.png", "b.png", "c.png"]));
        assert_eq!(f.current(), Some(paths(&["c.png"])[0].as_path()));
        f.add(&paths(&[".x.png"])[0]);
        assert_eq!(f.pictures.len(), 3);
    }

    #[test]
    fn steps_wrap_at_the_ends_and_home_and_end_jump_there() {
        let mut f = Folder {
            pictures: paths(&["a", "b", "c"]),
            at: 0,
        };
        assert!(f.step(Step::Previous));
        assert_eq!(f.at, 2);
        assert!(f.step(Step::Next));
        assert_eq!(f.at, 0);
        assert!(!f.step(Step::First));
        assert!(f.step(Step::Last));
        assert_eq!(f.at, 2);
        let mut one = Folder::of(PathBuf::from("/home/u/a.png"));
        assert!(!one.step(Step::Next));
    }

    #[test]
    fn removing_the_last_picture_shows_the_one_before() {
        let mut f = Folder {
            pictures: paths(&["a", "b", "c"]),
            at: 1,
        };
        f.remove_current();
        assert_eq!((f.current(), f.at), (Some(paths(&["c"])[0].as_path()), 1));
        f.remove_current();
        assert_eq!(f.current(), Some(paths(&["a"])[0].as_path()));
        f.remove_current();
        assert_eq!(f.current(), None);
    }
}
