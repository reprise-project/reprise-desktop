//! The pictures of the open picture's folder, in name order or the order of the Explorer window
//! that opened it, and which one shows.

use repriseapp::thumbs::named_read;
use reprisefs::listing::Item;
use reprisefs::media::Media;
use reprisekit::controls::shellview::{Field, SortBy};
use reprisekit::tr;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

/// A Details field and whether ascending.
pub type Order = (Field, bool);

/// Natural name order, unless a launch named another ([`Field::from_sort_arg`]).
pub const BY_NAME: Order = (Field::Name, true);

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
    /// The current picture's file is no longer in the folder.
    pub gone: bool,
}

impl Folder {
    /// `path` alone, until its folder's listing lands.
    pub fn of(path: PathBuf) -> Folder {
        Folder {
            pictures: vec![path],
            ..Folder::default()
        }
    }

    pub fn current(&self) -> Option<&Path> {
        self.pictures.get(self.at).map(PathBuf::as_path)
    }

    /// A shown picture the listing lacks keeps its place: until it is left when its file is gone,
    /// for good when [`list`] leaves such a name out.
    pub fn listed(&mut self, mut pictures: Vec<PathBuf>) {
        let Some(current) = self.current().map(Path::to_path_buf) else {
            self.pictures = pictures;
            self.at = 0;
            return;
        };
        let found = pictures.iter().position(|p| *p == current);
        self.gone = found.is_none() && listable(&current);
        let at = match found {
            Some(i) => i,
            None => {
                let i = self.place_in(&pictures, &current);
                pictures.insert(i, current);
                i
            }
        };
        self.pictures = pictures;
        self.at = at;
    }

    /// Behind the nearest picture before `current` that is still listed, as the listing can be in
    /// any [`Order`]; by name when `current` stood alone.
    fn place_in(&self, listed: &[PathBuf], current: &Path) -> usize {
        if self.pictures.len() < 2 {
            return listed.partition_point(|p| by_name(p, current).is_lt());
        }
        let places: HashMap<&PathBuf, usize> = listed.iter().zip(0..).collect();
        let mut before = self.pictures[..self.at].iter().rev();
        before.find_map(|p| places.get(p)).map_or(0, |i| i + 1)
    }

    /// A picture just written joins in name order when [`list`] would list it; the current one
    /// stays.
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

    /// Wraps at either end, as a slideshow does. True when another picture is current.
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
        let moved = to != self.at;
        self.go(to);
        moved
    }

    /// Makes picture `to` the current one. The one before leaves the list if it is gone.
    pub fn go(&mut self, to: usize) {
        let from = std::mem::replace(&mut self.at, to);
        if from != to && std::mem::take(&mut self.gone) {
            self.pictures.remove(from);
            self.at -= usize::from(from < to);
        }
    }

    /// True when `path` was the current picture: the next one is current then, or the one before
    /// when it was the last.
    pub fn remove(&mut self, path: &Path) -> bool {
        let Some(i) = self.pictures.iter().position(|p| p == path) else {
            return false;
        };
        self.pictures.remove(i);
        if i != self.at {
            self.at -= usize::from(i < self.at);
            return false;
        }
        self.at = i.min(self.pictures.len().saturating_sub(1));
        self.gone = false;
        true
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

/// Whether [`list`] lists a file named as `p` is.
fn listable(p: &Path) -> bool {
    !hidden(p) && repriseapp::decode::is_viewable(p)
}

fn by_name(a: &Path, b: &Path) -> std::cmp::Ordering {
    reprisekit::names::natural_cmp(&name(a), &name(b)).then_with(|| a.cmp(b))
}

/// What a picture goes by in an [`Order`], ahead of its name.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    File(SortBy),
    Taken(Option<i64>),
    Pixels(Option<(u64, u32)>),
}

/// Whether [`list`] reads each picture to put a folder in order of `field`.
pub fn reads_pictures(field: Field) -> bool {
    matches!(field, Field::Taken | Field::Dimensions)
}

/// Given up on as Explorer's columns do ([`named_read`]).
fn facts(path: &Path) -> Option<Media> {
    let p = path.to_path_buf();
    named_read(path, move || Ok(reprisefs::media::picture(&p))).ok()?
}

/// The pictures straight inside `dir` that the viewer decodes, hidden files left out. A picture
/// that states no date taken or size goes before those that do.
pub fn list(dir: &Path, order: Order) -> io::Result<Vec<PathBuf>> {
    list_reading(dir, order, facts)
}

/// [`list`], with `read` telling a picture's date taken and size.
fn list_reading(
    dir: &Path,
    (field, asc): Order,
    read: impl Fn(&Path) -> Option<Media>,
) -> io::Result<Vec<PathBuf>> {
    let globs = match field {
        Field::Kind => reprisefs::apps::mime_globs(),
        _ => reprisefs::apps::MimeDb::empty(),
    };
    let pictures = || -> io::Result<Vec<Item>> {
        let items = reprisefs::listing::try_read_dir(dir, &globs)?;
        Ok((items.into_iter())
            .filter(|it| listable(&it.path) && it.path.is_file())
            .collect::<Vec<Item>>())
    };
    let mut items = pictures()?;
    let mut facts: HashMap<PathBuf, Option<Media>> = HashMap::new();
    if reads_pictures(field) {
        facts.extend(items.iter().map(|it| (it.path.clone(), read(&it.path))));
        // The reads can take minutes on a slow drive, and pictures come and go meanwhile.
        items = pictures()?;
    }
    let mut fact = |path: &Path| match facts.remove(path) {
        Some(known) => known,
        None => read(path),
    };
    let mut out: Vec<(Key, reprisekit::names::NaturalKey, PathBuf)> = (items.into_iter())
        .map(|mut it| {
            it.describe(&globs);
            let by = match field {
                Field::Taken => Key::Taken(fact(&it.path).and_then(|m| m.taken)),
                Field::Dimensions => Key::Pixels(fact(&it.path).and_then(|m| m.pixels())),
                _ => Key::File(SortBy::file(field, false, it.size, &it.kind, it.modified)),
            };
            (by, reprisekit::names::natural_key(&it.name), it.path)
        })
        .collect();
    out.sort();
    if !asc {
        out.reverse();
    }
    Ok(out.into_iter().map(|(_, _, p)| p).collect())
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
        let names: Vec<String> = list(dir.path(), BY_NAME)
            .unwrap()
            .iter()
            .map(|p| name(p))
            .collect();
        assert_eq!(names, ["beach.webp", "img2.gif", "Img9.JPG", "img10.png"]);
    }

    #[test]
    fn a_folder_lists_in_the_order_it_was_launched_with() {
        let dir = tempfile::tempdir().unwrap();
        for (n, len) in [("b.png", 3), ("a.png", 1), ("c.jpg", 2), ("d.png", 2)] {
            std::fs::write(dir.path().join(n), vec![0; len]).unwrap();
        }
        let names = |order: Order| -> Vec<String> {
            list(dir.path(), order)
                .unwrap()
                .iter()
                .map(|p| name(p))
                .collect()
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
    fn a_folder_sorted_by_date_taken_or_dimensions_lists_by_what_each_picture_states() {
        use image::ImageEncoder as _;
        let dir = tempfile::tempdir().unwrap();
        let photo = |name: &str, year: Option<&str>, (w, h): (u32, u32)| {
            let mut bytes = Vec::new();
            let mut enc = image::codecs::jpeg::JpegEncoder::new(&mut bytes);
            if let Some(year) = year {
                let head = b"MM\0*\0\0\0\x08\0\x01\x87\x69\0\x04\0\0\0\x01\0\0\0\x1a\0\0\0\0";
                let date = b"\0\x01\x90\x03\0\x02\0\0\0\x14\0\0\0\x2c\0\0\0\0";
                let taken = format!("{year}:05:01 10:00:00\0");
                let tiff = [&head[..], date, taken.as_bytes()].concat();
                enc.set_exif_metadata(tiff).unwrap();
            }
            let px = vec![0; (w * h * 3) as usize];
            enc.write_image(&px, w, h, image::ExtendedColorType::Rgb8)
                .unwrap();
            std::fs::write(dir.path().join(name), bytes).unwrap();
        };
        photo("a.jpg", Some("2003"), (30, 10));
        photo("b.jpg", Some("1965"), (10, 40));
        photo("c.jpg", None, (40, 40));
        std::fs::write(dir.path().join("d.jpg"), b"not a picture").unwrap();
        let names = |field, asc| -> Vec<String> {
            let listed = list(dir.path(), (field, asc)).unwrap();
            listed.iter().map(|p| name(p)).collect()
        };
        assert_eq!(
            names(Field::Taken, true),
            ["c.jpg", "d.jpg", "b.jpg", "a.jpg"]
        );
        assert_eq!(
            names(Field::Dimensions, false),
            ["c.jpg", "b.jpg", "a.jpg", "d.jpg"]
        );
    }

    #[test]
    fn a_picture_that_came_or_went_while_the_others_were_read_is_listed_as_the_folder_is_now() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        for n in ["a.png", "b.png", "c.png"] {
            std::fs::write(at(n), b"").unwrap();
        }
        let taken = |path: &Path| {
            if path == at("b.png") {
                std::fs::remove_file(at("a.png")).unwrap();
                std::fs::write(at("d.png"), b"").unwrap();
            }
            Some(Media {
                taken: name(path).bytes().next().map(|b| -i64::from(b)),
                ..Media::default()
            })
        };
        assert_eq!(
            list_reading(dir.path(), (Field::Taken, true), taken).unwrap(),
            [at("d.png"), at("c.png"), at("b.png")]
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
        f.step(Step::Next);
        assert_eq!(f.pictures.len(), 3, "a name the listing leaves out stays");
    }

    #[test]
    fn a_picture_that_is_gone_leaves_the_list_with_the_step_off_it() {
        for (step, at) in [
            (Step::Next, "c.png"),
            (Step::Previous, "a.png"),
            (Step::First, "a.png"),
            (Step::Last, "c.png"),
        ] {
            let mut f = Folder::of(paths(&["b.png"]).remove(0));
            f.listed(paths(&["a.png", "c.png"]));
            assert_eq!(f.position(), "2 of 3", "it keeps its place while it shows");
            assert!(f.step(step));
            assert_eq!(f.pictures, paths(&["a.png", "c.png"]));
            assert_eq!(f.current(), Some(paths(&[at])[0].as_path()));
        }
    }

    #[test]
    fn a_picture_that_is_gone_keeps_its_place_in_a_listing_in_any_order() {
        for (before, at, listed, after) in [
            ("dcba", 1, "dba", "dcba"),
            ("dcba", 1, "edba", "edcba"),
            ("dcba", 2, "da", "dba"),
            ("dcba", 2, "a", "ba"),
            ("cadb", 3, "cad", "cadb"),
        ] {
            let paths = |names: &str| -> Vec<PathBuf> {
                let names = names.chars().map(|n| format!("/home/u/Pictures/{n}.png"));
                names.map(PathBuf::from).collect()
            };
            let mut f = Folder {
                pictures: paths(before),
                at,
                ..Folder::default()
            };
            let current = f.current().map(Path::to_path_buf);
            f.listed(paths(listed));
            assert_eq!(f.pictures, paths(after), "{before} listed as {listed}");
            assert_eq!(f.current().map(Path::to_path_buf), current);
        }
    }

    #[test]
    fn a_saved_picture_joins_in_name_order_and_a_hidden_one_does_not() {
        let mut f = Folder {
            pictures: paths(&["b.png", "c.png"]),
            at: 1,
            ..Folder::default()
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
            ..Folder::default()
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
    fn removing_a_picture_moves_off_it_and_off_no_other() {
        for (at, removed, moved, current) in [
            (1, "a", false, "b"),
            (1, "b", true, "c"),
            (1, "c", false, "b"),
            (2, "c", true, "b"),
            (1, "x", false, "b"),
        ] {
            let mut f = Folder {
                pictures: paths(&["a", "b", "c"]),
                at,
                ..Folder::default()
            };
            assert_eq!(f.remove(&paths(&[removed])[0]), moved);
            let current = &paths(&[current])[0];
            assert_eq!(f.current(), Some(current.as_path()), "{at} less {removed}");
        }
        let mut one = Folder::of(PathBuf::from("/home/u/a.png"));
        assert!(one.remove(Path::new("/home/u/a.png")));
        assert_eq!(one.current(), None);
    }
}
